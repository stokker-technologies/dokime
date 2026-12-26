/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Indexed Stream Windows

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;

// Third Party Imports
use arrow_array::TimestampNanosecondArray;
use arrow_array::{Array, BooleanArray, RecordBatch, StructArray, UInt64Array};
use harmos_query::transform::{FieldPath, FieldPathExecution};

// Local Imports
use crate::telemetry::aggregates::{self, Numeric, Values};
use crate::telemetry::previews::{self, Bucket};
use crate::{Error, Result, Store};
use harmos_query::{Number, Point};

/* === Constants === */

/// The Fewest Display Bins [`NumericWindow::steady`] Places. From Here a Plot Draws a Line Whose Regrouping Shows as
/// Flicker; a Smaller Request Reads a Few Values and Keeps Its Exact Budget.
const STEADY_BINS: usize = 64;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct SampleWindow<'a> {
    pub execution: &'a str,
    pub streams: &'a [String],

    /// Row Fields to Read; Empty Reads Every Field.
    pub fields: &'a [String],

    /// The Execution Position Every Selected Stream Reads After.
    pub after: u64,
    pub through: u64,
    pub start_ns: i64,
    pub end_ns: i64,
    pub latest: bool,
    pub limit: NonZeroUsize,
}

#[derive(Clone, Copy)]
pub struct NumericWindow<'a> {
    pub execution: &'a str,
    pub stream: &'a str,
    pub field: &'a str,
    pub after: u64,
    pub through: u64,
    pub start_ns: i64,
    pub end_ns: i64,
    pub bins: NonZeroUsize,

    /// Place Bins at Fixed Times, Not From the Window's Start, So Pages of a Growing Run Draw Their Shared Samples
    /// Alike. Its Bins Are Never Wider, at Up to a Quarter More of Them Plus One.
    pub steady: bool,
}

/// Fixed-Width Display Bins of a Window, Filled From Its Rows or Time Buckets.
pub(crate) struct WindowBins {
    start_ns: i128,
    width: i128,
    bins: Vec<Option<Bucket>>,
    /// Values of Buckets Split Across Bins Beyond Their Edge and Extreme Values, Counted in Their First Value's Bin.
    uncounted: Vec<u64>,
}

#[derive(Clone, Debug)]
pub struct NumericBin {
    pub start_ns: i64,
    pub end_ns: i64,
    pub count: u64,
    pub first_ns: i64,
    pub last_ns: i64,
    pub min_ns: i64,
    pub max_ns: i64,
    pub min: f64,
    pub max: f64,
    pub first: f64,
    pub last: f64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn stream_names(&self, execution: &str) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT stream FROM streams WHERE execution=?1 ORDER BY stream")?;
        Ok(statement.query_map([execution], |row| row.get(0))?.collect::<std::result::Result<_, _>>()?)
    }

    #[tracing::instrument(level = "debug", name = "plot.bounds", skip_all)]
    pub fn numeric_bounds(&self, execution: &str, stream: &str, field: &str, through: u64) -> Result<Option<(i64, i64)>> {
        let window = NumericWindow {
            execution,
            stream,
            field,
            through,
            after: 0,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            bins: NonZeroUsize::MIN,
            steady: false,
        };
        if let Some(envelope) = self.envelope(window)? {
            return Ok(previews::bounds(&envelope));
        }
        let mut bounds = None::<(i64, i64)>;
        self.numeric_values(window, |_, time, _| {
            bounds = Some(bounds.map_or((time, time), |(start, end)| (start.min(time), end.max(time))));
            Ok(())
        })?;
        Ok(bounds)
    }

    /// Read a Window's Numeric Column Batch by Batch; Booleans Read as Zero and One.
    pub(crate) fn numeric_batches(
        &self, window: NumericWindow<'_>, mut read: impl FnMut(&RecordBatch, &Numeric<'_>) -> Result<()>,
    ) -> Result<()> {
        let path = FieldPath::from(format!("payload.{}", window.field).as_str());
        self.evaluated_batches(window, &[window.field.into()], |batch| {
            if let Ok(column) = aggregates::numeric(&batch, window.field) {
                read(&batch, &column)?;
            } else if let Some(flags) = path.array(&batch).ok().and_then(|array| array.as_any().downcast_ref::<BooleanArray>().cloned()) {
                let values = (0..flags.len()).map(|row| u64::from(flags.value(row))).collect::<Vec<_>>();
                read(
                    &batch,
                    &Numeric {
                        values: Values::Unsigned(values.into()),
                        nulls: flags.logical_nulls(),
                    },
                )?;
            }
            Ok(true)
        })
    }

    /// Visit a Window's Valid Finite Values With Their Positions and Source Times, in Row Order.
    pub(crate) fn numeric_values(&self, window: NumericWindow<'_>, mut read: impl FnMut(u64, i64, f64) -> Result<()>) -> Result<()> {
        self.numeric_batches(window, |batch, column| visit(batch, column, &mut read))
    }

    pub fn numeric_bins(&self, window: NumericWindow<'_>) -> Result<Vec<NumericBin>> {
        let bounds = self.envelope(window)?.as_ref().and_then(previews::bounds);
        self.display_bins(window, bounds)
    }

    /// A Window's Display Bins, Its Unbounded Ends Narrowed to the Field's Value `bounds`.
    pub(crate) fn display_bins(&self, window: NumericWindow<'_>, bounds: Option<(i64, i64)>) -> Result<Vec<NumericBin>> {
        let window = match bounds {
            Some((start, end)) => {
                let start_ns = if window.start_ns == i64::MIN { start } else { window.start_ns };
                let end_ns = if window.end_ns == i64::MAX { end.max(start_ns) } else { window.end_ns };
                NumericWindow { start_ns, end_ns, ..window }
            }
            None => window,
        };
        if let Some(bins) = self.preview_bins(window)? {
            return Ok(bins);
        }
        let mut bins = WindowBins::new(&window)?;
        self.numeric_values(window, |position, time, value| bins.push(position, time, value))?;
        Ok(bins.finish())
    }
}

impl WindowBins {
    pub(crate) fn new(window: &NumericWindow<'_>) -> Result<Self> {
        if window.end_ns < window.start_ns {
            return Err(Error::Invalid("Read Plot Window: Choose Increasing Bounds".into()));
        }
        let (mut start_ns, mut bins) = (i128::from(window.start_ns), window.bins.get());
        let span = (i128::from(window.end_ns) - start_ns + 1).max(1);
        let mut width = ((span + bins as i128 - 1) / bins as i128).max(1);
        if window.steady && bins >= STEADY_BINS {
            // Bins of Whole Cells, Which Widen Each Time the Window Has Outgrown Them by One.
            let cell = i128::from(previews::cell(width));
            width = width / cell * cell;
            start_ns = start_ns.div_euclid(width) * width;
            bins = ((i128::from(window.end_ns) - start_ns) / width + 1) as usize;
        }
        Ok(Self {
            start_ns,
            width,
            bins: vec![None; bins],
            uncounted: vec![0; bins],
        })
    }

    pub(crate) fn width(&self) -> i128 {
        self.width
    }

    /// Merge One Value Into Its Bin; Values Outside the Window Belong to No Bin.
    pub(crate) fn push(&mut self, position: u64, time: i64, value: f64) -> Result<()> {
        self.point(Point { time_ns: time, position, value });
        Ok(())
    }

    fn point(&mut self, point: Point) {
        let index = usize::try_from((i128::from(point.time_ns) - self.start_ns) / self.width).ok();
        match index.and_then(|index| self.bins.get_mut(index)) {
            Some(Some(bin)) => bin.merge(&Bucket::new(point)),
            Some(empty) => *empty = Some(Bucket::new(point)),
            None => (),
        }
    }

    /// Merge a Bucket Into Its Bin; One Spanning Several Bins Puts Its Edge and Extreme Values in Theirs.
    pub(crate) fn merge(&mut self, bucket: &Bucket) {
        let index = |time: i64| usize::try_from((i128::from(time) - self.start_ns) / self.width).ok();
        let first = index(bucket.first.time_ns);
        if first != index(bucket.last.time_ns) {
            let mut points = [bucket.first, bucket.min, bucket.max, bucket.last];
            points.sort_by_key(|point| point.position);
            let mut split = 0;
            for (at, point) in points.iter().enumerate() {
                if at == 0 || points[at - 1].position != point.position {
                    self.point(*point);
                    split += 1;
                }
            }
            if let Some(uncounted) = first.and_then(|first| self.uncounted.get_mut(first)) {
                *uncounted += bucket.count - split;
            }
            return;
        }
        match first.and_then(|first| self.bins.get_mut(first)) {
            Some(Some(bin)) => bin.merge(bucket),
            Some(empty) => *empty = Some(*bucket),
            None => (),
        }
    }

    pub(crate) fn finish(self) -> Vec<NumericBin> {
        let counted = |(bin, uncounted): (&Option<Bucket>, &u64)| {
            bin.as_ref().map(|bin| NumericBin {
                count: bin.count + uncounted,
                ..previews::bin(bin)
            })
        };
        self.bins.iter().zip(&self.uncounted).filter_map(counted).collect()
    }
}

/* === Public Functions === */

/// Visit One Batch's Valid Finite Values With Their Positions and Source Times, in Row Order.
pub(crate) fn visit(batch: &RecordBatch, column: &Numeric<'_>, mut read: impl FnMut(u64, i64, f64) -> Result<()>) -> Result<()> {
    visit_numbers(batch, column, |position, time, value| read(position, time, value.float()))
}

/// Visit One Batch's Valid Finite Values in Their Column's Kind, With Their Positions and Source Times, in Row Order.
pub(crate) fn visit_numbers(batch: &RecordBatch, column: &Numeric<'_>, mut read: impl FnMut(u64, i64, Number) -> Result<()>) -> Result<()> {
    let metadata = batch.column(0).as_any().downcast_ref::<StructArray>().ok_or(Error::Corrupt("sample metadata differs"))?;
    let positions = metadata.column_by_name("position").unwrap().as_any().downcast_ref::<UInt64Array>().unwrap();
    let times = metadata.column_by_name("source_time").unwrap().as_any().downcast_ref::<TimestampNanosecondArray>().unwrap();
    for row in (0..batch.num_rows()).filter(|row| column.valid(*row)) {
        let value = match &column.values {
            Values::Signed(values) => Number::Signed(values[row]),
            Values::Unsigned(values) => Number::Unsigned(values[row]),
            Values::Float(values) if values[row].is_finite() => Number::Float(values[row]),
            Values::Float(_) => continue,
        };
        read(positions.value(row), times.value(row), value)?;
    }
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
