/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Reduced Plot Windows

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeMap, HashMap},
    mem,
    sync::{Arc, Mutex},
};

// Third Party Imports
use arrow_array::{Float64Array, Int64Array, RecordBatch};
use arrow_schema::{DataType, Field, Schema};
use harmos_query::transform::{
    FieldPath, FieldPathExecution, Transform,
    downsample::{self, Algorithm},
};
use harmos_query::{Aggregate, TableWriter};
use prost_types::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

// Local Imports
use crate::scalar::{self, ScalarValue};
use crate::store::wait_lock;
use crate::stream_windows::{self, WindowBins};
use crate::telemetry::aggregates::{NumericSummary, Ranked};
use crate::telemetry::previews;
use crate::{Error, NumericBin, NumericWindow, Result, Store};
use dokime_protocol::model::Downsample;
use dokime_protocol::model::Value;
use harmos_query::{Grid, Totals};

use dokime_protocol::host::Statistics;
use dokime_protocol::host::plots::NullableNumber;
use dokime_protocol::host::plots::PlotBoxSummary;
use dokime_protocol::host::plots::PlotColumn;
use dokime_protocol::host::plots::PlotHistogramBin;
use dokime_protocol::host::plots::PlotHistogramSeries;

use dokime_protocol::model::value;

/* === Constants === */

/// Sealed Fields Whose Ranks Stay in Memory; Each Holds a Few Encoded Values.
const RANKED_FIELDS: usize = 1024;

/* === Macros === */

/* === Type Aliases === */

type SharedRanks = Arc<Mutex<Option<Vec<u8>>>>;

/* === Structs === */

#[derive(Debug, Default, PartialEq)]
pub struct TimeSummary {
    pub count: u64,
    pub min: Option<Value>,
    pub max: Option<Value>,
    pub mean: Option<Value>,
    pub median: Option<Value>,
    pub std: Option<f64>,
    pub rms: Option<f64>,
}

#[derive(Debug, Default, PartialEq)]
pub struct HistogramRead {
    pub series: PlotHistogramSeries,
    pub mean: Option<Value>,
    pub std: Option<f64>,
    pub mode: Option<Value>,
}

/// One Window's Moments, Its Exact Median (None While a Live Full History Waits for Its Seal) and What a Plot Draws.
struct Selected {
    moments: NumericSummary,
    median: Option<ScalarValue>,
    bins: Vec<NumericBin>,
    grid: Option<Grid>,
}

/// The Values Within a Box's Fences Bound Its Whiskers; the First Values Beyond Them Are Its Outliers.
struct Whiskers {
    fences: [f64; 2],
    bound: usize,
    lower: Option<f64>,
    upper: Option<f64>,
    outliers: Vec<f64>,
    count: u64,
}

/// A Sealed Field's Exact Full-Range Median and Percentiles.
#[derive(Serialize, Deserialize)]
struct Ranks {
    median: ScalarValue,
    percentiles: BTreeMap<u8, ScalarValue>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn sampled_time_series_window(
        &self, window: NumericWindow<'_>, technique: Downsample, limit: usize,
    ) -> Result<(PlotColumn, TimeSummary, u64)> {
        if limit == 0 {
            return Err(Error::Data("supply a positive raw limit or at least three LTTB vertices"));
        }
        let boolean = self.boolean_window(window)?;
        // Raw and numeric LTTB read their points directly. Neither consumes a MinMax preview.
        let draw_bins = technique != Downsample::Raw && (boolean || technique != Downsample::Lttb);
        let (summary, bins) = self.series_window(window, boolean, draw_bins)?;
        let count = summary.count;
        if count > limit as u64 && !boolean && technique == Downsample::Lttb && limit < 3 {
            return Err(Error::Data("supply at least three LTTB vertices or include every selected sample"));
        }
        if technique == Downsample::Raw && count > limit as u64 {
            return Err(Error::Data("narrow the raw plot window or select downsampling"));
        }
        if count > limit as u64 && draw_bins {
            return Ok((binned(&bins, boolean && technique != Downsample::MinMax), summary, count));
        }
        let schema = Arc::new(Schema::new(vec![
            Field::new("time", DataType::Int64, false),
            Field::new("x", DataType::Float64, false),
            Field::new("y", DataType::Float64, false),
        ]));
        let mut writer = TableWriter::new(schema.clone())?;
        self.read_numeric_batches(window, |batch| {
            writer.push(&batch, &mut || Ok(()))?;
            Ok(())
        })?;
        let table = writer.finish()?;
        let table = if count > limit as u64 {
            table.transform(
                &Transform::Downsample(downsample::Downsample {
                    max_rows: limit,
                    algorithm: Algorithm::Lttb,
                    axis: Some(FieldPath { fields: vec!["x".into()] }),
                    value: Some(FieldPath { fields: vec!["y".into()] }),
                }),
                &mut || Ok(()),
            )?
        } else {
            table
        };
        let mut reader = table.reader()?;
        let mut column = PlotColumn::default();
        while let Some(batch) = reader.next(&mut || Ok(()))? {
            let times = batch.column(0).as_any().downcast_ref::<Int64Array>().unwrap();
            let ys = batch.column(2).as_any().downcast_ref::<Float64Array>().unwrap();
            for row in 0..batch.num_rows() {
                column.instants.push(instant(times.value(row)));
                column.x.push(number(times.value(row) as f64 / 1e9));
                column.y.push(NullableNumber { value: Some(ys.value(row)) });
            }
        }
        Ok((column, summary, count))
    }
    pub(crate) fn boolean_window(&self, window: NumericWindow<'_>) -> Result<bool> {
        let field = FieldPath::from(format!("payload.{}", window.field).as_str());
        if !self.has_projection(window)? {
            let codec = self.codec(&*self.reader()?, window.execution, window.stream)?;
            return Ok(field.field(codec.schema.as_ref())?.data_type() == &DataType::Boolean);
        }
        let mut boolean = false;
        self.evaluated_batches(window, &[window.field.into()], |batch| {
            boolean = field.field(batch.schema().as_ref())?.data_type() == &DataType::Boolean;
            Ok(false)
        })?;
        Ok(boolean)
    }
    fn read_numeric_batches(&self, window: NumericWindow<'_>, mut read: impl FnMut(RecordBatch) -> Result<()>) -> Result<()> {
        let mut times = Vec::new();
        let mut values = Vec::new();
        let rows = self.storage_settings().flush_rows.get();
        self.numeric_values(window, |_, time, value| {
            times.push(time);
            values.push(value);
            if times.len() >= rows {
                let xs = times.iter().map(|time| (*time as i128 - window.start_ns as i128) as f64 / 1e9).collect::<Vec<_>>();
                read(RecordBatch::try_from_iter(vec![
                    ("time", Arc::new(Int64Array::from(mem::take(&mut times))) as _),
                    ("x", Arc::new(Float64Array::from(xs)) as _),
                    ("y", Arc::new(Float64Array::from(mem::take(&mut values))) as _),
                ])?)?;
            }
            Ok(())
        })?;
        if !times.is_empty() {
            let xs = times.iter().map(|time| (*time as i128 - window.start_ns as i128) as f64 / 1e9).collect::<Vec<_>>();
            read(RecordBatch::try_from_iter(vec![
                ("time", Arc::new(Int64Array::from(times)) as _),
                ("x", Arc::new(Float64Array::from(xs)) as _),
                ("y", Arc::new(Float64Array::from(values)) as _),
            ])?)?;
        }
        Ok(())
    }
    pub fn numeric_rms(&self, window: &NumericWindow<'_>) -> Result<f64> {
        Ok(self.numeric_summary(*window)?.rms)
    }
    /// A Series' Moments and Exact Median Over Its Window.
    pub fn series_summary(&self, window: &NumericWindow<'_>) -> Result<TimeSummary> {
        series(&self.selected(*window, false, false)?, self.boolean_window(*window)?)
    }
    #[tracing::instrument(level = "debug", name = "plot.preview", skip_all)]
    fn series_window(&self, window: NumericWindow<'_>, boolean: bool, bins: bool) -> Result<(TimeSummary, Vec<NumericBin>)> {
        let selected = self.selected(window, bins, false)?;
        Ok((series(&selected, boolean)?, selected.bins))
    }
    /// A Window's Moments, Exact Median and, When Asked, Display Bins or Value Histogram: the Field's Incremental
    /// Statistics When the Window Selects Every Value, Whose Median Waits for the Seal, Otherwise One Pass Over It.
    fn selected(&self, window: NumericWindow<'_>, bins: bool, histogram: bool) -> Result<Selected> {
        if let Some(envelope) = self.envelope(window)? {
            return Ok(Selected {
                moments: NumericSummary::of(envelope.totals())?,
                median: if histogram { None } else { self.sealed_ranks(window)?.map(|ranks| ranks.median) },
                bins: if bins { self.display_bins(window, previews::bounds(&envelope))? } else { Vec::new() },
                grid: if histogram { envelope.grid().cloned() } else { None },
            });
        }
        let settings = self.storage_settings();
        let (mut totals, mut next) = (Totals::default(), 0);
        let mut ranked = Ranked::new(settings.query_bytes.get());
        let mut display = bins.then(|| WindowBins::new(&window)).transpose()?;
        let mut grid = histogram.then(|| Grid::new(settings.previews.histogram_bins.get()));
        self.numeric_batches(window, |batch, column| {
            column.total(&mut totals, &mut next);
            if !histogram {
                ranked.extend(&column.values, |row| column.valid(row))?;
            }
            if let Some(grid) = &mut grid {
                column.each(|value| grid.push(value.float()));
            }
            match &mut display {
                Some(display) => stream_windows::visit(batch, column, |position, time, value| display.push(position, time, value)),
                None => Ok(()),
            }
        })?;
        Ok(Selected {
            moments: NumericSummary::of(&totals)?,
            median: if histogram { None } else { Some(ranked.finish(&[Aggregate::Median])?.remove(0)) },
            bins: display.map_or_else(Vec::new, WindowBins::finish),
            grid,
        })
    }
    /// A Sealed Field's Exact Full-Range Ranks, Ranked Once; None While Its Execution Is Open.
    fn sealed_ranks(&self, window: NumericWindow<'_>) -> Result<Option<Ranks>> {
        let sealed =
            self.reader()?.query_row("SELECT state=2 FROM executions WHERE id=?1", [window.execution], |row| row.get(0)).optional()?;
        if sealed != Some(true) {
            return Ok(None);
        }
        let key =
            format!("{}{}:{}/{}:{}", ranks_prefix(window.execution), window.stream.len(), window.stream, window.field.len(), window.field);
        let failed = || Error::Data("restart after the field rank cache failed");
        let shared = self.ranks.lock().map_err(|_| failed())?.shared(&key);
        // A Field Ranked by Another Reader Is Awaited, Never Ranked Twice; the Store Lock Is Not Held Meanwhile.
        let mut ranked = wait_lock(&shared)?;
        if ranked.is_none() {
            *ranked = self.reader()?.query_row("SELECT payload FROM administration WHERE id=?1", [&key], |row| row.get(0)).optional()?;
        }
        if ranked.is_none() {
            let (median, percentiles) = self.numeric_order_statistics(window, &[5, 95, 99])?;
            *ranked = Some(postcard::to_allocvec(&Ranks { median, percentiles })?);
        }
        Ok(Some(postcard::from_bytes(ranked.as_deref().unwrap_or_default())?))
    }
    /// Retain a Sealed Execution's Ranked Fields So Reads After a Restart Need Not Rank Them Again.
    pub fn retain_ranks(&self, execution: &str) -> Result<()> {
        let prefix = ranks_prefix(execution);
        let failed = || Error::Data("restart after the field rank cache failed");
        let ranks = self.ranks.lock().map_err(|_| failed())?.prefixed(&prefix);
        // A Ranking Holds Its Field While It Reads Through the Storage Backend, Whose Snapshot Closes Need the Writer;
        // Await Every Field Before Taking the Writer, So Neither Waits for the Other.
        let ranks = ranks.into_iter().map(|(key, ranked)| Ok((key, wait_lock(&ranked)?.clone()))).collect::<Result<Vec<_>>>()?;
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        for (key, payload) in &ranks {
            if let Some(payload) = payload {
                transaction.execute(
                    "INSERT INTO administration VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
                    params![key, payload],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    }
    #[tracing::instrument(level = "debug", name = "plot.statistics", skip_all)]
    pub fn numeric_statistics(&self, window: &NumericWindow<'_>) -> Result<Statistics> {
        let moments = self.numeric_summary(*window)?;
        if moments.count == 0 || self.boolean_window(*window)? {
            return Ok(Statistics {
                count: moments.count,
                ..Default::default()
            });
        }
        // A Whole-Stream Read Ranks a Sealed Field Once, and Estimates an Open One's Ranks From Its Histogram, Within One Fine Bin.
        let envelope = self.envelope(*window)?;
        let sealed = if envelope.is_some() { self.sealed_ranks(*window)? } else { None };
        let estimate =
            |percentile: u8| envelope.as_ref().and_then(|envelope| envelope.grid()?.percentile(percentile)).map(ScalarValue::Float);
        let (median, ranks) = match (sealed, estimate(50)) {
            (Some(ranks), _) => (ranks.median, ranks.percentiles),
            (None, Some(median)) => (
                median,
                [5, 95, 99]
                    .into_iter()
                    .map(|percentile| Ok((percentile, estimate(percentile).ok_or(Error::Data("rank an empty histogram"))?)))
                    .collect::<Result<_>>()?,
            ),
            (None, None) => self.numeric_order_statistics(*window, &[5, 95, 99])?,
        };
        Ok(Statistics {
            count: moments.count,
            min: Some(scalar::wire(&moments.min)?),
            max: Some(scalar::wire(&moments.max)?),
            mean: Some(scalar::wire(&moments.average)?),
            sum: Some(scalar::wire(&moments.sum)?),
            stddev: moments.standard_deviation,
            median: Some(scalar::wire(&median)?),
            p05: Some(scalar::wire(&ranks[&5])?),
            p95: Some(scalar::wire(&ranks[&95])?),
            p99: Some(scalar::wire(&ranks[&99])?),
            first: Some(scalar::wire(&moments.first)?),
            last: Some(scalar::wire(&moments.last)?),
        })
    }
    pub fn time_series_window(&self, window: NumericWindow<'_>) -> Result<(PlotColumn, TimeSummary, u64)> {
        let boolean = self.boolean_window(window)?;
        let (summary, bins) = self.series_window(window, boolean, true)?;
        let count = summary.count;
        Ok((binned(&bins, boolean), summary, count))
    }
    /// The Window's Values in `bins` Equal Bins From Its Lowest to Its Highest Value, With Its Moments and Modal Bin.
    /// Zero Bins Follow the Sample Count.
    pub fn histogram_window(&self, window: NumericWindow<'_>, bins: usize) -> Result<HistogramRead> {
        let selected = self.selected(window, false, true)?;
        histogram(&selected.moments, selected.grid.as_ref(), bins)
    }
    /// The Window's Exact Quartiles, Tukey Whiskers and First `maximum_outliers` Outliers in Row Order, as the Library's
    /// Box Summary, From One Pass; Only a Window Beyond the Query Budget Is Read Again for Its Whiskers.
    pub fn box_window(&self, window: NumericWindow<'_>, maximum_outliers: usize) -> Result<(PlotBoxSummary, u64)> {
        let budget = self.storage_settings().query_bytes.get() / 2;
        let (mut totals, mut next) = (Totals::default(), 0);
        let mut ranked = Ranked::new(budget);
        let mut kept = Some(Vec::new());
        self.numeric_batches(window, |batch, column| {
            column.total(&mut totals, &mut next);
            stream_windows::visit(batch, column, |_, _, value| {
                if let Some(values) = &mut kept {
                    values.push(value);
                    if values.len() * size_of::<f64>() > budget {
                        kept = None;
                    }
                }
                ranked.push(&ScalarValue::Float(value))
            })
        })?;
        let summary = NumericSummary::of(&totals)?;
        let quartiles = ranked.finish(&[Aggregate::Percentile(25), Aggregate::Median, Aggregate::Percentile(75)])?;
        let [ScalarValue::Float(q1), ScalarValue::Float(median), ScalarValue::Float(q3)] = quartiles[..] else {
            return Ok(Default::default());
        };
        let mut whiskers = Whiskers::new(q1, q3, maximum_outliers);
        match &kept {
            Some(values) => values.iter().for_each(|value| whiskers.push(*value)),
            None => self.numeric_values(window, |_, _, value| {
                whiskers.push(value);
                Ok(())
            })?,
        }
        whiskers.outliers.sort_by(f64::total_cmp);
        let count = whiskers.count;
        Ok((boxed(&summary, [q1, median, q3], whiskers)?, count))
    }
    /// An Open Execution's Whole-Field Box From the Field's Envelope, So a Refresh Reads Only the Rows Saved Since:
    /// Count and Extremes Exact, Quartiles and Whiskers Within One Fine Histogram Bin, Outliers Listed at the Seal.
    /// None for a Window the Envelope Cannot Serve, Which Reads Its Rows Instead.
    pub fn live_box_window(&self, window: NumericWindow<'_>) -> Result<Option<PlotBoxSummary>> {
        let Some(envelope) = self.envelope(window)? else { return Ok(None) };
        let summary = NumericSummary::of(envelope.totals())?;
        let (Some(grid), Some(min), Some(max)) = (envelope.grid(), scalar::number(&summary.min), scalar::number(&summary.max)) else {
            return Ok(None);
        };
        let [Some(q1), Some(median), Some(q3)] = [25, 50, 75].map(|percentile| grid.percentile(percentile)) else { return Ok(None) };
        // Each Fine Bin Stands for Its Values by Its Edges, Clamped to the Field's Extremes.
        let mut whiskers = Whiskers::new(q1, q3, 0);
        for bin in grid.bins(grid.resolution()).into_iter().filter(|bin| bin.count > 0) {
            whiskers.push(bin.lower.max(min));
            whiskers.push(bin.upper.min(max));
        }
        Ok(Some(boxed(&summary, [q1, median, q3], whiskers)?))
    }
    fn numeric_order_statistics(&self, window: NumericWindow<'_>, percentiles: &[u8]) -> Result<(ScalarValue, BTreeMap<u8, ScalarValue>)> {
        let statistics = [Aggregate::Median].into_iter().chain(percentiles.iter().copied().map(Aggregate::Percentile)).collect::<Vec<_>>();
        let mut ranked = Ranked::new(self.storage_settings().query_bytes.get());
        self.numeric_batches(window, |_, column| ranked.extend(&column.values, |row| column.valid(row)))?;
        let mut values = ranked.finish(&statistics)?;
        let median = values.remove(0);
        Ok((median, percentiles.iter().copied().zip(values).collect()))
    }
}

impl Whiskers {
    /// Tukey Fences 1.5 Interquartile Ranges Beyond the Quartiles, Scaled as the Library Scales Them.
    fn new(q1: f64, q3: f64, bound: usize) -> Self {
        let scale = q1.abs().max(q3.abs());
        let fences = if scale == 0.0 {
            [0.0, 0.0]
        } else {
            let (lower, upper) = (q1 / scale, q3 / scale);
            let spread = upper - lower;
            [(lower - 1.5 * spread) * scale, (upper + 1.5 * spread) * scale]
        };
        Self {
            fences,
            bound,
            lower: None,
            upper: None,
            outliers: Vec::new(),
            count: 0,
        }
    }
    fn push(&mut self, value: f64) {
        if value < self.fences[0] || value > self.fences[1] {
            self.count += 1;
            if self.outliers.len() < self.bound {
                self.outliers.push(value);
            }
        } else {
            self.lower = Some(self.lower.map_or(value, |lower| lower.min(value)));
            self.upper = Some(self.upper.map_or(value, |upper| upper.max(value)));
        }
    }
}

/// Sealed Fields' Exact Full-Range Ranks by Execution, Stream and Field; a Field's Readers Share One Ranking.
/// The Least Recently Read Field Goes First Past `RANKED_FIELDS`; a Retained Field Is Read Back From the Database.
#[derive(Default)]
pub(crate) struct RankCache {
    fields: HashMap<String, (u64, SharedRanks)>,
    reads: u64,
}

impl RankCache {
    fn shared(&mut self, key: &str) -> SharedRanks {
        self.reads += 1;
        if let Some((read, shared)) = self.fields.get_mut(key) {
            *read = self.reads;
            return shared.clone();
        }
        if self.fields.len() >= RANKED_FIELDS
            && let Some(oldest) = self.fields.iter().min_by_key(|(_, (read, _))| *read).map(|(key, _)| key.clone())
        {
            self.fields.remove(&oldest);
        }
        let shared = SharedRanks::default();
        self.fields.insert(key.into(), (self.reads, shared.clone()));
        shared
    }
    fn prefixed(&self, prefix: &str) -> Vec<(String, SharedRanks)> {
        self.fields.iter().filter(|(key, _)| key.starts_with(prefix)).map(|(key, (_, shared))| (key.clone(), shared.clone())).collect()
    }
    pub(crate) fn forget(&mut self, prefix: &str) {
        self.fields.retain(|key, _| !key.starts_with(prefix));
    }
}

/* === Public Functions === */

/* === Private Functions === */

pub(crate) fn ranks_prefix(execution: &str) -> String {
    format!("field-ranks/{}:{execution}/", execution.len())
}

fn wired(median: &Option<ScalarValue>) -> Result<Option<Value>> {
    median.as_ref().filter(|median| !matches!(median, ScalarValue::Missing | ScalarValue::Null)).map(scalar::wire).transpose()
}

fn series(selected: &Selected, boolean: bool) -> Result<TimeSummary> {
    summary(&selected.moments, &selected.median, boolean)
}

/// The Statistics a Trace Table Shows; Booleans and Empty Windows Report Only Their Count.
pub(crate) fn summary(moments: &NumericSummary, median: &Option<ScalarValue>, boolean: bool) -> Result<TimeSummary> {
    if boolean || moments.count == 0 {
        return Ok(TimeSummary {
            count: moments.count,
            ..Default::default()
        });
    }
    Ok(TimeSummary {
        count: moments.count,
        min: Some(scalar::wire(&moments.min)?),
        max: Some(scalar::wire(&moments.max)?),
        mean: Some(scalar::wire(&moments.average)?),
        median: wired(median)?,
        std: Some(moments.standard_deviation),
        rms: Some(moments.rms),
    })
}

/// A Series Drawn Through Each Bin's First, Extreme and Last Values in Time Order; Booleans Keep Their Edges.
pub(crate) fn binned(bins: &[NumericBin], boolean: bool) -> PlotColumn {
    let mut points = Vec::with_capacity(bins.len() * if boolean { 2 } else { 4 });
    for bin in bins {
        let mut extrema = [(bin.first_ns, bin.first), (bin.min_ns, bin.min), (bin.max_ns, bin.max), (bin.last_ns, bin.last)];
        if boolean {
            extrema[1] = extrema[3];
        }
        let extrema = if boolean { &mut extrema[..2] } else { &mut extrema[..] };
        extrema.sort_by_key(|point| point.0);
        for &point in extrema.iter() {
            if points.last() != Some(&point) {
                points.push(point);
            }
        }
    }
    PlotColumn {
        x: points.iter().map(|(at, _)| number(*at as f64 / 1e9)).collect(),
        instants: points.iter().map(|(at, _)| instant(*at)).collect(),
        y: points.iter().map(|(_, value)| NullableNumber { value: Some(*value) }).collect(),
        ..Default::default()
    }
}

/// Readable Bins for a Sample Count.
pub fn default_bins(samples: u64) -> usize {
    ((samples as f64).sqrt().ceil() as usize).clamp(5, 30)
}

/// The mode is the midpoint of the most populated fine bin (lowest wins ties).
/// Use the sample grid before display rebinning, and the exact value for constant samples.
pub(crate) fn histogram(summary: &NumericSummary, grid: Option<&Grid>, bins: usize) -> Result<HistogramRead> {
    let Some(grid) = grid.filter(|_| summary.count > 0) else {
        return Ok(Default::default());
    };
    let count = summary.count;
    let (bins, mode) = if summary.min == summary.max {
        let v = scalar::number(&summary.min).ok_or(Error::Data("Read Numeric Histogram"))?;
        (vec![PlotHistogramBin { lower: v, upper: v, count }], Some(scalar::wire(&summary.min)?))
    } else {
        let mode = grid.bins(grid.resolution()).into_iter().rev().max_by_key(|b| b.count).map(|b| number(b.lower.midpoint(b.upper)));
        let bins = grid
            .bins(if bins == 0 { default_bins(count) } else { bins })
            .into_iter()
            .map(|b| PlotHistogramBin {
                lower: b.lower,
                upper: b.upper,
                count: b.count,
            })
            .collect();
        (bins, mode)
    };
    Ok(HistogramRead {
        series: PlotHistogramSeries { bins, count, ..Default::default() },
        mean: Some(scalar::wire(&summary.average)?),
        std: Some(summary.standard_deviation),
        mode,
    })
}

fn boxed(summary: &NumericSummary, [q1, median, q3]: [f64; 3], whiskers: Whiskers) -> Result<PlotBoxSummary> {
    Ok(PlotBoxSummary {
        count: summary.count,
        min: Some(scalar::wire(&summary.min)?),
        max: Some(scalar::wire(&summary.max)?),
        q1: Some(number(q1)),
        median: Some(number(median)),
        q3: Some(number(q3)),
        lower_whisker: whiskers.lower.unwrap_or_default(),
        upper_whisker: whiskers.upper.unwrap_or_default(),
        outliers: whiskers.outliers,
        ..Default::default()
    })
}

fn number(value: f64) -> Value {
    Value { kind: Some(value::Kind::Number(value)) }
}
fn instant(at_ns: i64) -> String {
    Timestamp {
        seconds: at_ns.div_euclid(1_000_000_000),
        nanos: at_ns.rem_euclid(1_000_000_000) as i32,
    }
    .to_string()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use rusqlite::Connection;

    use super::*;

    // A Ranking Needs the Storage Backend, and the Backend the Writer, So Holding the Writer While Awaiting a Ranking Deadlocks.
    #[test]
    fn retaining_ranks_waits_for_a_running_ranking_without_the_writer() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path())?;
        let key = format!("{}field", ranks_prefix("execution"));
        let shared = store.ranks.lock().unwrap().shared(&key);
        let mut ranking = shared.lock().unwrap();
        let retaining = {
            let store = store.clone();
            std::thread::spawn(move || store.retain_ranks("execution"))
        };
        // The Cache, This Test and the Retaining Thread Each Hold the Field Once Retaining Has Selected It.
        while Arc::strong_count(&shared) < 3 {
            std::thread::yield_now();
        }
        let writer = Connection::open(root.path().join("evidence/storage.sqlite3"))?;
        writer.busy_timeout(Duration::ZERO)?;
        let selected = Instant::now();
        while selected.elapsed() < Duration::from_millis(500) {
            writer.execute_batch("BEGIN IMMEDIATE; ROLLBACK").expect("retaining ranks held the writer");
            std::thread::sleep(Duration::from_millis(1));
        }
        *ranking = Some(vec![7]);
        drop(ranking);
        retaining.join().unwrap()?;
        let saved: Vec<u8> = store.lock()?.query_row("SELECT payload FROM administration WHERE id=?1", [&key], |row| row.get(0))?;
        assert_eq!(saved, [7]);
        Ok(())
    }

    #[test]
    fn rank_cache_drops_the_least_recently_read_field() {
        let mut cache = RankCache::default();
        let first = cache.shared("first");
        for index in 1..RANKED_FIELDS {
            cache.shared(&format!("field-{index}"));
        }
        assert!(Arc::ptr_eq(&first, &cache.shared("first")));
        cache.shared("newest");
        assert_eq!(cache.fields.len(), RANKED_FIELDS);
        assert!(cache.fields.contains_key("first"));
        assert!(!cache.fields.contains_key("field-1"));
        cache.forget("field-");
        assert_eq!(cache.prefixed("").len(), 2);
    }
}
