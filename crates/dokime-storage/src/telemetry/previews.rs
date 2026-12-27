/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Durable Field Envelopes, Kept as Harmos Bucket Summary Continuations, and Closed Chunks' Time Bucket Pyramids

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, btree_map::Entry};
use std::num::{NonZeroU64, NonZeroUsize};

// Third Party Imports
use arrow_array::{Array, RecordBatch, StructArray};
use arrow_schema::{DataType, Fields};
use harmos_domain::model::storage::StorageCursor;
use harmos_domain::model::storage::query::transform::statistics::BucketSummary;
use harmos_query::transform::FieldPath;
use harmos_query::{Buckets, Point, Totals};
use rayon::prelude::*;
use rusqlite::{OptionalExtension, params};

// Local Imports
use super::aggregates;
use super::config::PreviewSettings;
use crate::stream_windows::{self, WindowBins};
use crate::{BatchSelection, Error, NumericBin, NumericWindow, Result, Store};

/* === Constants === */

/// Each Pyramid Level's Buckets Span This Many of the Level Below.
const LEVEL_RATIO: i64 = 4;

/// Grid Cells per Display Bin; Only Values in a Cell Spanning Two Bins Can Hide Behind the Cell's Own Extremes.
const CELLS_PER_BIN: i64 = 4;

/// Totals Span 2 to This Power as Many Nanoseconds as the Time Cells Beside Them, So Few of Them Total a Window.
const TOTALS_SCALE: u32 = 4;

/* === Macros === */

/* === Type Aliases === */

/// A Field's Typed Totals, Value Histogram and One Time Bucket Spanning Its Values, at One Cut.
pub(crate) type Envelope = Buckets;

/// Power-of-Two Time Cells of a Field's Values, by Ordinal.
pub(crate) type Cells = BTreeMap<i64, Bucket>;
pub(crate) type CellTotals = BTreeMap<i64, Totals>;

/* === Structs === */

/// A Time Bucket's Value Count and Its First, Least, Greatest and Last Values With Their Times and Positions.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Bucket {
    pub count: u64,
    pub first: Point,
    pub min: Point,
    pub max: Point,
    pub last: Point,
}

/// One Closed Chunk's Previews of a Field.
pub(crate) struct Pyramid {
    /// Each Level's Power-of-Two Bucket Width and Encoded Buckets, From the Finest.
    pub levels: Vec<(i64, Vec<u8>)>,
    /// The Values' Encoded [`CellTotals`] at the [`totals_width`] of the Finest Level.
    pub totals: Vec<u8>,
}

/// A Closed Chunk's Rows, Source-Time Span and the Encoded Previews a Read Asked for, None When Too Coarse or Unsaved.
struct Chunk {
    first: u64,
    last: u64,
    start_ns: Option<i64>,
    end_ns: Option<i64>,
    buckets: Option<Vec<u8>>,
    totals: Option<(i64, Vec<u8>)>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Bucket {
    pub(crate) fn new(point: Point) -> Self {
        Self {
            count: 1,
            first: point,
            min: point,
            max: point,
            last: point,
        }
    }

    /// Merge Another Bucket; Equal Values Keep the Earliest Point.
    pub(crate) fn merge(&mut self, other: &Self) {
        let order = |point: &Point| (point.time_ns, point.position);
        self.count += other.count;
        if order(&other.first) < order(&self.first) {
            self.first = other.first;
        }
        if order(&other.last) > order(&self.last) {
            self.last = other.last;
        }
        if other.min.value.total_cmp(&self.min.value).then(order(&other.min).cmp(&order(&self.min))).is_lt() {
            self.min = other.min;
        }
        if other.max.value.total_cmp(&self.max.value).reverse().then(order(&other.max).cmp(&order(&self.max))).is_lt() {
            self.max = other.max;
        }
    }
}

impl Store {
    /// A Field's Envelope Through a Window's Cut When the Window Selects Every Value of the Field: the Saved
    /// Envelope, Extended by Harmos With the Rows Committed After It.
    pub(crate) fn envelope(&self, window: NumericWindow<'_>) -> Result<Option<Envelope>> {
        if window.after != 0 || self.has_projection(window)? {
            return Ok(None);
        }
        let saved = {
            let connection = self.reader()?;
            let Some(file) = self.stream_file(&connection, window.execution, window.stream)? else {
                return Ok(None);
            };
            let saved: Option<(i64, i64, i64, Vec<u8>)> = connection
                .prepare_cached("SELECT through,start_ns,end_ns,payload FROM stream_previews WHERE file=?1 AND field=?2")?
                .query_row(params![file, window.field], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .optional()?;
            // Only a Whole-Stream Read May Stand In for Previews the Writer Has Not Saved Yet.
            if saved.is_none()
                && (window.start_ns != i64::MIN
                    || window.end_ns != i64::MAX
                    || connection
                        .prepare_cached("SELECT EXISTS(SELECT 1 FROM stream_previews WHERE file=?1)")?
                        .query_row([file], |row| row.get(0))?
                    || connection
                        .prepare_cached("SELECT COALESCE(MAX(last),0) FROM arrow_chunks WHERE file=?1")?
                        .query_row([file], |row| row.get::<_, i64>(0))? as u64
                        > window.through)
            {
                return Ok(None);
            }
            saved
        };
        let prior = match saved {
            Some((through, start_ns, end_ns, payload)) => {
                if window.through < through as u64 || window.start_ns > start_ns || window.end_ns < end_ns {
                    return Ok(None);
                }
                Some((through as u64, payload))
            }
            None => None,
        };
        let partial = prior.is_none();
        let selection = BatchSelection {
            after: prior.as_ref().map_or(0, |(through, _)| *through),
            ..BatchSelection::from(window)
        };
        let Some(read) = self.stream_read(selection, &[window.field.to_owned()])? else {
            return Ok(None);
        };
        if read.through < selection.after {
            return Ok(None);
        }
        // Harmos Folds a Bucket Summary Over Every Stored Column, So the Rows After the Saved Envelope Are Read
        // Through the Field's Projection and Folded Here, as the Writer Folds Them.
        let cut = StorageCursor {
            history: read.snapshot.at().history.clone(),
            sequence: read.through,
        };
        let settings = self.storage_settings().previews;
        let fold = || -> Result<Envelope> {
            let mut envelope = open(settings, window.field, cut, prior.map(|(_, payload)| payload))?;
            self.window(&read, selection.after, read.through, (window.start_ns, window.end_ns), &mut |batch| {
                envelope.extend(&batch, &mut || Ok(()))?;
                Ok(true)
            })?;
            Ok(envelope)
        };
        let envelope = fold();
        self.check_read()?;
        match envelope {
            Ok(envelope) if partial && envelope.buckets().len() == 0 => Ok(None),
            Ok(envelope) => Ok(Some(envelope)),
            // An Envelope of Other Settings Falls Back to the Rows.
            Err(error) => {
                tracing::debug!(%error, stream = window.stream, field = window.field, "field envelope unavailable");
                Ok(None)
            }
        }
    }

    /// A Bounded Window's Display Bins, Filled From Its [`Store::preview_cells`] at [`cell`] Width.
    pub(crate) fn preview_bins(&self, window: NumericWindow<'_>) -> Result<Option<Vec<NumericBin>>> {
        if window.start_ns == i64::MIN || window.end_ns == i64::MAX || self.has_projection(window)? {
            return Ok(None);
        }
        let mut bins = WindowBins::new(&window)?;
        self.preview_cells(window, cell(bins.width()), false)?.0.values().for_each(|bucket| bins.merge(bucket));
        Ok(Some(bins.finish()))
    }

    /// A Bounded Window's Values Gathered Into Power-of-Two Time Cells of `cell` Nanoseconds and, With `totals`, Totaled
    /// Into Cells of the [`totals_width`] Beside Them: Closed Chunks Give Their Previews No Coarser Than a Cell Where the
    /// Window Cuts None of Their Cells, and Every Other Chunk Its Rows, So the Cells Never Depend on How Rows Were Chunked.
    pub(crate) fn preview_cells(&self, window: NumericWindow<'_>, cell: i64, totals: bool) -> Result<(Cells, CellTotals)> {
        let mut cells = (Cells::new(), CellTotals::new());
        let total = totals_width(cell);
        let chunks = {
            let connection = self.reader()?;
            let Some(file) = self.stream_file(&connection, window.execution, window.stream)? else {
                return Ok(cells);
            };
            connection
                .prepare_cached(
                    "SELECT c.first,c.last,c.start_ns,c.end_ns,(SELECT p.payload FROM chunk_buckets p WHERE p.chunk=c.id AND p.field=?4 \
                    AND p.width<=?5 ORDER BY p.width DESC LIMIT 1),t.width,t.payload FROM arrow_chunks c LEFT JOIN chunk_totals t \
                    ON t.chunk=c.id AND t.field=?4 AND t.width<=?6 WHERE c.file=?1 AND c.last>?2 AND c.first<=?3 ORDER BY c.first",
                )?
                .query_map(
                    params![file, window.after as i64, window.through as i64, window.field, cell, if totals { total } else { 0 }],
                    |row| {
                        Ok(Chunk {
                            first: row.get::<_, i64>(0)? as u64,
                            last: row.get::<_, i64>(1)? as u64,
                            start_ns: row.get(2)?,
                            end_ns: row.get(3)?,
                            buckets: row.get(4)?,
                            totals: row.get::<_, Option<i64>>(5)?.zip(row.get(6)?),
                        })
                    },
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        // A Bound on a Cell's Edge Cuts No Cell, So a Chunk Crossing It Still Gives Its Previews on This Side.
        let edge = if totals { total } else { cell };
        let (starts, ends) = (window.start_ns.rem_euclid(edge) == 0, window.end_ns.rem_euclid(edge) == edge - 1);
        let span = window.start_ns..=window.end_ns;
        // Runs of Chunks Without Usable Previews Are Read as Rows; Chunks Wholly Outside the Window Are Skipped.
        let (mut covered, mut gaps, mut lower, mut open) = (Vec::new(), Vec::new(), window.after, None);
        for chunk in chunks {
            let outside =
                chunk.end_ns.is_some_and(|end| end < window.start_ns) || chunk.start_ns.is_some_and(|start| start > window.end_ns);
            let whole = chunk.first > window.after
                && chunk.last <= window.through
                && chunk.start_ns.is_some_and(|start| starts || start >= window.start_ns)
                && chunk.end_ns.is_some_and(|end| ends || end <= window.end_ns);
            match chunk.buckets.filter(|_| whole && !outside && (!totals || chunk.totals.is_some())) {
                Some(buckets) => covered.push((buckets, chunk.totals)),
                None if !outside => {
                    open.get_or_insert(lower);
                    continue;
                }
                None => (),
            }
            gaps.extend(open.take().map(|after| (after, chunk.first - 1)));
            lower = chunk.last;
        }
        gaps.extend(open.map(|after| (after, window.through)));
        let corrupt = |_| Error::Corrupt("chunk preview differs");
        let decoded = covered
            .par_iter()
            .map(|(buckets, totals)| {
                let buckets = postcard::from_bytes::<Vec<Bucket>>(buckets).map_err(corrupt)?;
                let totals = match totals {
                    Some((width, totals)) => Some((*width, postcard::from_bytes::<CellTotals>(totals).map_err(corrupt)?)),
                    None => None,
                };
                Ok((buckets, totals))
            })
            .collect::<Result<Vec<_>>>()?;
        // A Preview No Coarser Than a Cell Keeps Each Bucket Within One Cell.
        for (buckets, totals) in decoded {
            for bucket in buckets.into_iter().filter(|bucket| span.contains(&bucket.first.time_ns)) {
                gather(&mut cells.0, bucket.first.time_ns.div_euclid(cell), bucket);
            }
            if let Some((width, totals)) = totals {
                // A Cell's First Nanosecond May Precede Every Value and So an Uncut Window's Start; Its Values Do Not.
                for (ordinal, part) in totals {
                    let at = i128::from(ordinal) * i128::from(width);
                    if (!starts || at >= i128::from(window.start_ns)) && (!ends || at <= i128::from(window.end_ns)) {
                        cells.1.entry(ordinal.div_euclid(total / width)).or_default().merge(&part);
                    }
                }
            }
        }
        for (after, through) in gaps.into_iter().filter(|(after, through)| after < through) {
            self.numeric_batches(NumericWindow { after, through, ..window }, |batch, column| {
                stream_windows::visit_numbers(batch, column, |position, time_ns, value| {
                    let point = Point { time_ns, position, value: value.float() };
                    gather(&mut cells.0, time_ns.div_euclid(cell), Bucket::new(point));
                    if totals {
                        cells.1.entry(time_ns.div_euclid(total)).or_default().push(position, value);
                    }
                    Ok(())
                })
            })?;
        }
        Ok(cells)
    }

    pub(crate) fn has_projection(&self, window: NumericWindow<'_>) -> Result<bool> {
        let plan = self.projection.lock().map_err(|_| Error::Data("restart after the projection lock failed"))?;
        Ok(plan.as_ref().is_some_and(|p| {
            p.cut.execution.identifier == window.execution
                && p.stream == window.stream
                && (!p.filters.is_empty() || p.fields.contains_key(window.field) || p.group.is_some())
        }))
    }
}

/* === Public Functions === */

/// The Bucket Summary Plan of One Field's Envelope; the Writer and Readers Share It.
pub(crate) fn plan(settings: PreviewSettings, field: &str, cut: StorageCursor, prior: Option<Vec<u8>>) -> BucketSummary {
    BucketSummary {
        time: FieldPath::from("_storage.source_time"),
        position: FieldPath::from("_storage.position"),
        value: FieldPath::from(format!("payload.{field}").as_str()),
        width_ns: NonZeroU64::MIN,
        max_buckets: NonZeroUsize::MIN,
        histogram: Some(settings.histogram_bins),
        source_cut: cut,
        prior,
    }
}

/// A Field's Envelope at a Cut, Continuing a Saved One.
pub(crate) fn open(settings: PreviewSettings, field: &str, cut: StorageCursor, prior: Option<Vec<u8>>) -> Result<Envelope> {
    Ok(Buckets::new(&plan(settings, field, cut, prior), &mut || Ok(()))?)
}

/// The Earliest and Latest Source Times of an Envelope's Values.
pub(crate) fn bounds(envelope: &Envelope) -> Option<(i64, i64)> {
    Some((envelope.buckets().next()?.first.time_ns, envelope.buckets().last()?.last.time_ns))
}

/// The Power-of-Two Time Cell Width for Display Bins of `width` Nanoseconds, [`CELLS_PER_BIN`] or More per Bin.
pub(crate) fn cell(width: i128) -> i64 {
    1_i64 << (width.min(i128::from(i64::MAX)) as i64 / CELLS_PER_BIN).max(1).ilog2()
}

/// The Power-of-Two Width of the Totals Beside Time Cells of `width` Nanoseconds.
pub(crate) fn totals_width(width: i64) -> i64 {
    1_i64 << (width.ilog2() + TOTALS_SCALE).min(62)
}

/// One Display Bin: Its Time Span, Count, Extremes and Edge Values.
pub(crate) fn bin(bucket: &Bucket) -> NumericBin {
    NumericBin {
        start_ns: bucket.first.time_ns,
        end_ns: bucket.last.time_ns,
        count: bucket.count,
        first_ns: bucket.first.time_ns,
        last_ns: bucket.last.time_ns,
        min_ns: bucket.min.time_ns,
        max_ns: bucket.max.time_ns,
        min: bucket.min.value,
        max: bucket.max.value,
        first: bucket.first.value,
        last: bucket.last.value,
    }
}

/// A Closed Chunk's Time Bucket Pyramid per Numeric Field: Its Finest Level Splits the Field's Span Into at Least
/// `buckets` Power-of-Two Widths, and Each Coarser Level Merges [`LEVEL_RATIO`] of Them, up to One Bucket. One Level of
/// Totals Goes With It.
pub(crate) fn pyramids(batch: &RecordBatch, buckets: NonZeroUsize) -> Result<Vec<(String, Pyramid)>> {
    numeric_fields(batch)?
        .into_par_iter()
        .map(|field| {
            let column = aggregates::numeric(batch, &field)?;
            let mut level = Cells::new();
            let mut points = Vec::new();
            stream_windows::visit_numbers(batch, &column, |position, time_ns, value| {
                points.push((position, time_ns, value));
                Ok(())
            })?;
            let (start, end) =
                points.iter().fold((i64::MAX, i64::MIN), |(start, end), (_, time_ns, _)| (start.min(*time_ns), end.max(*time_ns)));
            let span = (i128::from(end) - i128::from(start) + 1).max(1) as u128;
            let mut width = 1_i64 << span.div_ceil(buckets.get() as u128).next_power_of_two().ilog2().min(62);
            let mut totals = CellTotals::new();
            for (position, time_ns, value) in points {
                gather(&mut level, time_ns.div_euclid(width), Bucket::new(Point { time_ns, position, value: value.float() }));
                totals.entry(time_ns.div_euclid(totals_width(width))).or_default().push(position, value);
            }
            let totals = postcard::to_allocvec(&totals)?;
            let mut levels = Vec::new();
            loop {
                levels.push((width, postcard::to_allocvec(&level.values().collect::<Vec<_>>())?));
                if level.len() <= 1 || width > i64::MAX / LEVEL_RATIO {
                    return Ok((field, Pyramid { levels, totals }));
                }
                width *= LEVEL_RATIO;
                let mut coarser = Cells::new();
                for (ordinal, bucket) in level {
                    gather(&mut coarser, ordinal.div_euclid(LEVEL_RATIO), bucket);
                }
                level = coarser;
            }
        })
        .collect()
}

/// The Numeric Payload Fields of a Stored Sample Chunk, by Dotted Path.
pub(crate) fn numeric_fields(batch: &RecordBatch) -> Result<Vec<String>> {
    let payload = batch
        .column_by_name("payload")
        .and_then(|payload| payload.as_any().downcast_ref::<StructArray>())
        .ok_or(Error::Corrupt("stored sample payload differs"))?;
    let mut fields = Vec::new();
    numeric(payload.fields(), "", &mut fields);
    Ok(fields)
}

/* === Private Functions === */

/// Merge a Bucket Into Its Grid Cell.
pub(crate) fn gather(cells: &mut Cells, ordinal: i64, bucket: Bucket) {
    match cells.entry(ordinal) {
        Entry::Occupied(mut cell) => cell.get_mut().merge(&bucket),
        Entry::Vacant(cell) => _ = cell.insert(bucket),
    }
}

fn numeric(fields: &Fields, prefix: &str, output: &mut Vec<String>) {
    for field in fields {
        let name = if prefix.is_empty() { field.name().clone() } else { format!("{prefix}.{}", field.name()) };
        match field.data_type() {
            DataType::Struct(fields) => numeric(fields, &name, output),
            kind if kind.is_integer() || matches!(kind, DataType::Float32 | DataType::Float64) => output.push(name),
            _ => (),
        }
    }
}

/* === Tests === */
