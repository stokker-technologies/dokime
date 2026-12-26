/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Projected Saved and Live Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    cell::Cell,
    collections::BTreeMap,
    num::NonZeroUsize,
    sync::{Arc, atomic::Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

// Third Party Imports
use arrow_array::{Array, BooleanArray, RecordBatch, StructArray, TimestampNanosecondArray, UInt64Array};
use arrow_schema::{DataType, SchemaRef};
use arrow_select::filter::filter_record_batch;
use harmos_domain::model::storage::query::scalar::ScalarValue;
use harmos_domain::model::storage::query::transform::filter::{Clause, Compare, Condition, Filter, Term};
use harmos_domain::model::storage::query::{Query, RowSlice, Source, StreamSelection};
use harmos_query::transform::{
    FieldPath, Transform,
    project::{Project, Projection},
};
use harmos_query::{QueryArrow, columnar};
use harmos_storage::Snapshot;
use rusqlite::OptionalExtension;
use rusqlite::{Connection, params};

// Local Imports
use super::layout;
use crate::{Error, Result, Sample, SampleWindow, Store};

/* === Constants === */

/// Positions a Latest-First Read Covers in Its First Window; Each Earlier Window Doubles It.
const LATEST_WINDOW: u64 = 1 << 16;

/// Nanoseconds in One Windows `SystemTime` Tick.
const TICK: i128 = 100;

/// Source Time a Latest-First Read Before an End Covers in Its First Window; Each Earlier Window Doubles It.
const LATEST_SECONDS: i64 = 1_000_000_000;

/// Rows per Instant a Forward Pass May Read Before Instants Are Sought One by One Instead.
const SAMPLED_ROWS: usize = 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, Copy)]
pub struct BatchSelection<'a> {
    pub execution: &'a str,
    pub stream: &'a str,
    pub after: u64,
    pub through: u64,
    pub start_ns: i64,
    pub end_ns: i64,
}

/// One Selection's Stream Query: Its Snapshot, Source and Projection.
pub(super) struct StreamRead {
    pub(super) snapshot: Arc<Snapshot>,
    pub(super) selection: StreamSelection,
    project: Project,
    /// The Codec's Sample Layout, Which Projected Pages Are Nested Back Into.
    layout: SchemaRef,
    pub(super) through: u64,
    start_ns: i64,
    end_ns: i64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// The Backend File Holding One Execution Stream's Samples, Once It Saved Any.
    pub(crate) fn stream_file(&self, connection: &Connection, execution: &str, stream: &str) -> Result<Option<i64>> {
        let codec = self.codec(connection, execution, stream)?;
        let source = layout::source(&layout::key(stream, &codec)?)?;
        let scope = crate::records::scope(execution)?;
        Ok(connection
            .prepare_cached("SELECT id FROM storage_stream_files WHERE source=?1 AND scope=?2")?
            .query_row(params![source, scope.as_str()], |row| row.get(0))
            .optional()?)
    }

    /// The Last Saved Sample Position of a Stream in `(after, through]`, or 0 Without One.
    pub fn sample_frontier(&self, execution: &str, stream: &str, after: u64, through: u64) -> Result<u64> {
        let selection = BatchSelection {
            execution,
            stream,
            after,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
        };
        let Some(read) = self.stream_read(selection, &[])? else { return Ok(0) };
        let mut high = read.through;
        let mut width = LATEST_WINDOW;
        while high > after {
            let low = high.saturating_sub(width).max(after);
            let mut frontier = 0;
            self.window(&read, low, high, (i64::MIN, i64::MAX), &mut |batch| {
                frontier = frontier.max(positions(&batch)?.values().iter().copied().max().unwrap_or(0));
                Ok(true)
            })?;
            if frontier > 0 {
                return Ok(frontier);
            }
            (high, width) = (low, width.saturating_mul(2));
        }
        Ok(0)
    }
    /// The Saved Samples of a Stream in `(after, through]`: Whole Chunks Count From the Catalog, and Only a Chunk the
    /// Selection Cuts Is Read.
    pub fn sample_count(&self, execution: &str, stream: &str, after: u64, through: u64) -> Result<u64> {
        let selection = BatchSelection {
            execution,
            stream,
            after,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
        };
        let Some(read) = self.stream_read(selection, &[])? else { return Ok(0) };
        let chunks = {
            let connection = self.reader()?;
            let file = self.stream_file(&connection, execution, stream)?;
            connection
                .prepare_cached("SELECT first,last,rows FROM arrow_chunks WHERE file=?1 AND first<=?3 AND last>?2")?
                .query_map(params![file, after as i64, read.through.min(i64::MAX as u64) as i64], |row| {
                    Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64, row.get::<_, i64>(2)? as u64))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        let mut count = 0;
        for (first, last, rows) in chunks {
            if first > after && last <= read.through {
                count += rows;
                continue;
            }
            let (low, high) = (after.max(first - 1), read.through.min(last));
            self.window(&read, low, high, (i64::MIN, i64::MAX), &mut |batch| {
                count += batch.num_rows() as u64;
                Ok(true)
            })?;
        }
        Ok(count)
    }
    pub fn read_batches(
        &self, selection: BatchSelection<'_>, columns: &[String], mut read: impl FnMut(RecordBatch) -> Result<bool>,
    ) -> Result<()> {
        let span = tracing::debug_span!("source.read", stream = selection.stream, samples = tracing::field::Empty);
        let _entered = span.enter();
        let mut samples = 0;
        self.ordered_batches(selection, columns, false, |batch| {
            samples += batch.num_rows() as u64;
            Ok(if read(batch)? { i64::MIN } else { i64::MAX })
        })?;
        span.record("samples", samples);
        Ok(())
    }
    /// A Selection's Saved Samples Through `read`, Which Answers the Least Source Time It Still Wants.
    ///
    /// Forward, batches come in position order and an answer of `i64::MAX` ends the read. With `latest`, the read
    /// walks position windows back from the cut, each twice the last, and later windows select only samples at or
    /// after the least time answered, so an early answer reads the recent history, never the whole stream.
    pub(crate) fn ordered_batches(
        &self, selection: BatchSelection<'_>, columns: &[String], latest: bool, mut read: impl FnMut(RecordBatch) -> Result<i64>,
    ) -> Result<()> {
        let Some(stream) = self.stream_read(selection, columns)? else { return Ok(()) };
        let high = stream.through;
        if !latest {
            self.window(&stream, selection.after, high, (stream.start_ns, stream.end_ns), &mut |batch| Ok(read(batch)? != i64::MAX))?;
            return Ok(());
        }
        // The Least Source Time Still Wanted; `i64::MAX` Ends the Read.
        let least = Cell::new(i64::MIN);
        let mut deliver = |batch| {
            least.set(least.get().max(read(batch)?));
            Ok(least.get() != i64::MAX)
        };
        if stream.end_ns == i64::MAX {
            // Without an End, the Latest Samples Are the Last Saved: Walk Position Windows Back From the Cut.
            let (mut high, mut width) = (high, LATEST_WINDOW);
            while high > selection.after && least.get() != i64::MAX {
                let low = high.saturating_sub(width).max(selection.after);
                self.window(&stream, low, high, (stream.start_ns.max(least.get()), i64::MAX), &mut deliver)?;
                (high, width) = (low, width.saturating_mul(2));
            }
            return Ok(());
        }
        // Before an End, Walk Source-Time Windows Back From It, Each Twice the Last, Until One Reaches the Least Time
        // Still Wanted.
        let (mut end, mut width) = (stream.end_ns, LATEST_SECONDS);
        loop {
            let start = end.saturating_sub(width).max(stream.start_ns);
            self.window(&stream, selection.after, high, (start.max(least.get()), end), &mut deliver)?;
            if start <= least.get() || start == stream.start_ns {
                return Ok(());
            }
            (end, width) = (start - 1, width.saturating_mul(2));
        }
    }
    /// The Latest Present Row at or Before Each Ascending Instant, as One-Row Batches With Repeats Dropped.
    ///
    /// One Snapshot Serves Every Instant: the First Is Sought Back From It, Then One Forward Pass Through the Last
    /// Answers the Rest Unless It Outgrows a Seek per Instant.
    pub(crate) fn rows_at(
        &self, selection: BatchSelection<'_>, columns: &[String], instants: &[i64], present: &dyn Fn(&RecordBatch, usize) -> Result<bool>,
    ) -> Result<Vec<RecordBatch>> {
        type Found = Option<(i64, u64, RecordBatch)>;
        let (Some(&first), Some(&last)) = (instants.first(), instants.last()) else { return Ok(Vec::new()) };
        let Some(stream) = self.stream_read(BatchSelection { end_ns: last, ..selection }, columns)? else { return Ok(Vec::new()) };
        let mut offer = |found: &mut Found, batch: &RecordBatch, row: usize, times: &TimestampNanosecondArray| -> Result<()> {
            let key = (times.value(row), positions(batch)?.value(row));
            if found.as_ref().is_none_or(|(time, position, _)| key > (*time, *position)) && present(batch, row)? {
                *found = Some((key.0, key.1, batch.slice(row, 1)));
            }
            Ok(())
        };
        let seek = |instant: i64, offer: &mut dyn FnMut(&mut Found, &RecordBatch, usize, &TimestampNanosecondArray) -> Result<()>| {
            let mut found = None;
            let (mut end, mut width) = (instant, LATEST_SECONDS);
            loop {
                let start = end.saturating_sub(width).max(stream.start_ns);
                self.window(&stream, selection.after, stream.through, (start, end), &mut |batch| {
                    let times = source_times(&batch)?;
                    for row in 0..batch.num_rows() {
                        offer(&mut found, &batch, row, times)?;
                    }
                    Ok(true)
                })?;
                // A Row Found in This Window Is Later Than Any Earlier Window Holds.
                if found.is_some() || start == stream.start_ns {
                    return Ok::<_, Error>(found);
                }
                (end, width) = (start - 1, width.saturating_mul(2));
            }
        };
        let mut found = vec![None; instants.len()];
        found[0] = seek(first, &mut offer)?;
        let floor = found[0].as_ref().map_or(stream.start_ns, |(time, ..)| *time);
        let (mut rows, budget) = (0usize, instants.len().saturating_mul(SAMPLED_ROWS));
        self.window(&stream, selection.after, stream.through, (floor, last), &mut |batch| {
            rows += batch.num_rows();
            if rows > budget {
                return Ok(false);
            }
            let times = source_times(&batch)?;
            for row in 0..batch.num_rows() {
                // Each Row Answers the First Instant at or After It, and Through It Every Later One.
                let index = instants.partition_point(|instant| *instant < times.value(row));
                offer(&mut found[index], &batch, row, times)?;
            }
            Ok(true)
        })?;
        if rows > budget {
            for (index, instant) in instants.iter().enumerate().skip(1) {
                found[index] = seek(*instant, &mut offer)?;
            }
        }
        let mut sampled = Vec::<RecordBatch>::new();
        let mut previous: Option<(i64, u64)> = None;
        for index in 0..found.len() {
            if index > 0 && found[index - 1].as_ref().map(|(t, p, _)| (*t, *p)) > found[index].as_ref().map(|(t, p, _)| (*t, *p)) {
                found[index] = found[index - 1].clone();
            }
            // Later Instants Sampling the Same Row Share It.
            let Some((time, position, row)) = &found[index] else { continue };
            if previous.replace((*time, *position)) != Some((*time, *position)) {
                sampled.push(row.clone());
            }
        }
        Ok(sampled)
    }
    pub(crate) fn check_read(&self) -> Result<()> {
        if self.cancelled.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(Error::Data("start a new read after cancelling the query"));
        }
        Ok(())
    }
    /// The Selected Samples in Execution Position Order; Unless `latest`, Every Selected Sample Through the Last
    /// Returned, So a Next Page Reads After Its Position.
    pub fn sample_window(&self, window: SampleWindow<'_>) -> Result<Vec<Sample>> {
        let names = if window.streams.is_empty() { self.stream_names(window.execution)? } else { window.streams.to_vec() };
        let mut samples = BTreeMap::new();
        for stream in names {
            let codec = self.codec(&*self.reader()?, window.execution, &stream)?;
            self.read_batches(
                BatchSelection {
                    execution: window.execution,
                    stream: &stream,
                    after: window.after,
                    through: window.through,
                    start_ns: window.start_ns,
                    end_ns: window.end_ns,
                },
                window.fields,
                |batch| {
                    let mut last = 0;
                    for row in 0..batch.num_rows() {
                        let sample = codec.sample(&stream, &batch, row)?;
                        last = sample.position;
                        samples.insert(last, sample);
                        if samples.len() > window.limit.get() {
                            if window.latest {
                                samples.pop_first();
                            } else {
                                samples.pop_last();
                            }
                        }
                    }
                    // A Stream Ends Once Its Read Rows Pass the Page; Its Later Rows Lie Beyond Every Kept One.
                    Ok(window.latest || batch.num_rows() == 0 || samples.contains_key(&last))
                },
            )?;
        }
        Ok(samples.into_values().collect())
    }
    /// The Last Position of an Execution Storage Saved; Every Sample and Fact Through It Is Readable.
    pub fn accepted_frontier(&self, execution: &str) -> Result<u64> {
        self.readable_position(&*self.reader()?, execution)
    }
    pub(crate) fn all_samples(&self, execution: &str, through: u64) -> Result<Vec<Sample>> {
        self.sample_window(SampleWindow {
            execution,
            streams: &[],
            fields: &[],
            after: 0,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            latest: false,
            limit: NonZeroUsize::new(usize::MAX).unwrap(),
        })
    }

    /// Open a Selection's Stream Query at Its Saved Cut; None When It Selects No Time or the Stream Never Saved.
    pub(super) fn stream_read(&self, selection: BatchSelection<'_>, columns: &[String]) -> Result<Option<StreamRead>> {
        self.check_read()?;
        let codec = self.codec(&*self.reader()?, selection.execution, selection.stream)?;
        let DataType::Struct(fields) = codec.schema.field(1).data_type() else {
            return Err(Error::Corrupt("payload layout differs"));
        };
        for column in columns {
            let mut kind = codec.schema.field(1).data_type();
            for component in column.split('.') {
                let DataType::Struct(fields) = kind else {
                    return Err(Error::Declaration("Evaluate Expression: Select a Scalar Field Path from the Frozen Stream".into()));
                };
                kind = fields
                    .iter()
                    .find(|f| f.name() == component)
                    .ok_or(Error::Declaration("Evaluate Expression: Declare Every Projected Column in the Frozen Stream".into()))?
                    .data_type();
            }
        }
        // A Stream That Never Saved a Sample Has No File, and Its Schema May Not Be Saved Yet Either.
        if selection.start_ns > selection.end_ns || self.stream_file(&*self.reader()?, selection.execution, selection.stream)?.is_none() {
            return Ok(None);
        }
        let mut keys = if columns.is_empty() {
            fields.iter().map(|f| f.name().clone()).collect::<Vec<_>>()
        } else {
            columns.iter().map(|key| key.split('.').next().unwrap().to_owned()).collect()
        };
        keys.dedup();
        let storage = self.storage()?;
        let saved = storage.get_saved_position();
        // The Saved Cut Is Always a Complete Snapshot Frontier; Positions Past the Selection's Cut Are Dropped.
        let through = selection.through.min(saved.sequence);
        let snapshot = Arc::new(self.block(storage.snapshot(&saved))??);
        let metadata = layout::METADATA.iter().map(|name| format!("_storage.{name}"));
        let values = keys.iter().map(|key| format!("payload.{key}"));
        Ok(Some(StreamRead {
            snapshot,
            selection: StreamSelection {
                schema: layout::key(selection.stream, &codec)?,
                scope: Some(crate::records::scope(selection.execution)?),
                item: None,
                stream: None,
                source_start: None,
                source_end: None,
                after: selection.after,
            },
            project: Project {
                fields: metadata
                    .chain(values)
                    .map(|name| Projection {
                        field: FieldPath::from(name.as_str()),
                        name,
                    })
                    .collect(),
            },
            layout: codec.schema.clone(),
            through,
            start_ns: selection.start_ns,
            end_ns: selection.end_ns,
        }))
    }

    /// The Samples of a Stream Read at Positions `(low, high]` and Source Times `[start, end]`, in Dokime's Sample
    /// Layout; `read` Answers Whether It Wants More.
    pub(super) fn window(
        &self, stream: &StreamRead, low: u64, high: u64, (start, end): (i64, i64), read: &mut dyn FnMut(RecordBatch) -> Result<bool>,
    ) -> Result<()> {
        if start > end {
            return Ok(());
        }
        // Harmos Narrows a Scan to the Projected Columns Only When the Projection Comes First, So the Rows the
        // Widened Source Window Lets In Are Dropped Here Rather Than by a Leading Filter That Reads Every Column.
        let (source_start, source_end, exact) = source_window(start, end);
        let query = Query {
            at: stream.snapshot.at().clone(),
            source: Source::Stream(StreamSelection {
                after: low,
                source_start,
                source_end,
                ..stream.selection.clone()
            }),
            merge: None,
            transforms: vec![Transform::Project(stream.project.clone())],
            slice: RowSlice::default(),
        };
        let storage = self.storage()?;
        let mut reader = self.block(storage.query_snapshot(query, Arc::clone(&stream.snapshot)))??;
        while let Some(output) = self.block(reader.next())?? {
            self.check_read()?;
            let QueryArrow::Batch(batch) = output else { continue };
            let mut batch = columnar::nest(batch.as_record_batch(), &stream.layout)?;
            if exact.is_some() {
                let times = source_times(&batch)?;
                let inside =
                    times.iter().map(|time| Some(time.is_some_and(|time| (start..=end).contains(&time)))).collect::<BooleanArray>();
                if inside.true_count() < batch.num_rows() {
                    batch = filter_record_batch(&batch, &inside)?;
                }
            }
            // Later Windows Already Delivered the Rows Past This One.
            let inside = positions(&batch)?.values().iter().take_while(|position| **position <= high).count();
            if inside > 0 && !read(batch.slice(0, inside))? {
                return Ok(());
            }
            if inside < batch.num_rows() {
                return Ok(());
            }
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn source_times(batch: &RecordBatch) -> Result<&TimestampNanosecondArray> {
    batch
        .column(0)
        .as_any()
        .downcast_ref::<StructArray>()
        .and_then(|storage| storage.column_by_name("source_time"))
        .and_then(|times| times.as_any().downcast_ref::<TimestampNanosecondArray>())
        .ok_or(Error::Corrupt("sample metadata layout differs"))
}
fn positions(batch: &RecordBatch) -> Result<&UInt64Array> {
    batch
        .column(0)
        .as_any()
        .downcast_ref::<StructArray>()
        .and_then(|storage| storage.column_by_name("position"))
        .and_then(|positions| positions.as_any().downcast_ref::<UInt64Array>())
        .ok_or(Error::Corrupt("sample positions differ"))
}

/// A Source-Time Window `[start, end]` as Harmos Selects It, Plus the Filter That Keeps It Exact.
///
/// Harmos takes `SystemTime` bounds, which Windows keeps in 100 ns ticks, so the bounds widen to whole ticks on every
/// platform and a filter on the source time drops the rows the widening let in.
pub(super) fn source_window(start: i64, end: i64) -> (Option<SystemTime>, Option<SystemTime>, Option<Transform>) {
    if start == i64::MIN && end == i64::MAX {
        return (None, None, None);
    }
    let (start, end) = (i128::from(start), i128::from(end) + 1);
    let low = start.div_euclid(TICK) * TICK;
    let high = (end + TICK - 1).div_euclid(TICK) * TICK;
    let bound = |op, value| Term {
        field: FieldPath::from("_storage.source_time"),
        condition: Condition::Compare { op, value: ScalarValue::Datetime(value) },
        negate: false,
    };
    let exact = (low != start || high != end).then(|| {
        Transform::Filter(Filter {
            clauses: vec![Clause {
                terms: vec![bound(Compare::Ge, start), bound(Compare::Lt, end)],
            }],
        })
    });
    (Some(time(low)), Some(time(high)), exact)
}

fn time(nanoseconds: i128) -> SystemTime {
    let magnitude = Duration::from_nanos(u64::try_from(nanoseconds.unsigned_abs()).unwrap_or(u64::MAX));
    if nanoseconds < 0 { UNIX_EPOCH - magnitude } else { UNIX_EPOCH + magnitude }
}

/* === Tests === */
