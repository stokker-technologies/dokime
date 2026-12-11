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
    collections::BTreeMap,
    fs::File,
    io::BufReader,
    num::NonZeroUsize,
    path::Path,
    result,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

// Third Party Imports
use arrow_array::{BinaryArray, BooleanArray, Int64Array, RecordBatch, StructArray, UInt64Array};
use arrow_schema::{DataType, Field, Schema};
use arrow_select::filter::filter_record_batch;
use harmos_query::{Table, TableWriter};
use rusqlite::OptionalExtension;
use rusqlite::{Connection, Row, params};

// Local Imports
use super::layout;
use crate::ipc::BatchIndex;
use crate::{Error, Result, Sample, SampleWindow, Store, ipc};

/* === Constants === */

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

/// Immutable Source Blocks Belong to One Finite Read, Including Its Nested Plot Readers.
#[derive(Default)]
pub(crate) struct SampleReads {
    blocks: Mutex<BTreeMap<(String, u64), Arc<SampleBlock>>>,
    listed: AtomicUsize,
}

#[derive(Default)]
struct SampleBlock {
    value: Mutex<Option<Table>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl SampleReads {
    fn batch(
        &self, store: &Store, path: &Path, file: &mut Option<BufReader<File>>, index: &BatchIndex, projection: &ipc::Projection,
        maximum: usize,
    ) -> Result<RecordBatch> {
        store.check_read()?;
        let key = (path.to_string_lossy().into_owned(), index.offset);
        let block = {
            let mut blocks = self.blocks.lock().map_err(|_| Error::Data("start a new read after its source block lock failed"))?;
            blocks.entry(key).or_insert_with(|| Arc::new(SampleBlock::default())).clone()
        };
        let table = {
            let mut value = block.value.lock().map_err(|_| Error::Data("start a new read after its source block load failed"))?;
            store.check_read()?;
            if value.is_none() {
                let _span = tracing::debug_span!("source.block", samples = index.rows).entered();
                let buffer = ipc::read_query_buffer(opened(file, path)?, index, maximum)?;
                // Spill Retained Blocks So Earlier Blocks Do Not Accumulate Beyond the Query Working Budget.
                let schema = Arc::new(Schema::new(vec![Field::new("block", DataType::Binary, false)]));
                let batch = RecordBatch::try_new(schema.clone(), vec![Arc::new(BinaryArray::from_iter_values([buffer.as_slice()]))])?;
                let mut writer = TableWriter::new(schema)?;
                writer.push(&batch, &mut || {
                    store.check_read().map_err(|_| harmos_query::Error::InvalidInput {
                        field: "query",
                        reason: "start a new read after cancellation",
                    })
                })?;
                *value = Some(writer.finish()?);
            }
            value.as_ref().unwrap().clone()
        };
        let mut reader = table.reader()?;
        let batch = reader
            .next(&mut || {
                store.check_read().map_err(|_| harmos_query::Error::InvalidInput {
                    field: "query",
                    reason: "start a new read after cancellation",
                })
            })?
            .ok_or(Error::Corrupt("retained source block is absent"))?;
        let bytes = batch.column(0).as_any().downcast_ref::<BinaryArray>().ok_or(Error::Corrupt("retained source block layout differs"))?;
        let offsets = bytes.value_offsets();
        let buffer = bytes.values().slice_with_length(offsets[0] as usize, (offsets[1] - offsets[0]) as usize);
        ipc::decode_query_buffer(&buffer, index, projection, maximum)
    }
}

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

    /// Retain Original Source Blocks Through the Library's Bounded Spill Tables for This Request Only.
    pub fn reuse_sample_reads(&mut self) -> Result<()> {
        if self.cancelled.is_none() {
            return Err(Error::Data("start a finite read before retaining its sample blocks"));
        }
        self.sample_reads.get_or_insert_with(|| Arc::new(SampleReads::default()));
        Ok(())
    }

    /// The Distinct Saved Source Blocks This Request Has Read and the Catalog Chunks It Has Listed, Once It Retains Its
    /// Reads.
    pub fn sample_read_work(&self) -> (usize, usize) {
        self.sample_reads
            .as_ref()
            .map_or((0, 0), |reads| (reads.blocks.lock().map_or(0, |blocks| blocks.len()), reads.listed.load(Ordering::Relaxed)))
    }

    /// Isolate Mutable Expression Bindings While Sharing This Request's Cut, Cancellation and Results.
    pub fn independent_projection(&self) -> Self {
        let mut reader = self.clone();
        reader.projection = Arc::new(Mutex::new(None));
        reader
    }

    pub fn sample_frontier(&self, execution: &str, stream: &str, after: u64, through: u64) -> Result<u64> {
        let connection = self.reader()?;
        let Some(file) = self.stream_file(&connection, execution, stream)? else { return Ok(0) };
        // A File's Chunks Are Appended in Position Order, So Only Its Last Two Chunks Starting at or Before the Cut Matter:
        // The Newest May Straddle the Cut, and the One Before It Then Ends Below It. Seeking Them Keeps Reads Constant-Time.
        let through = through.min(i64::MAX as u64);
        let (mut frontier, mut partial) = (0, None::<u64>);
        let tail = connection
            .prepare_cached("SELECT first,last FROM arrow_chunks WHERE file=?1 AND first<=?2 ORDER BY first DESC LIMIT 2")?
            .query_map(params![file, through as i64], |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)))?
            .collect::<result::Result<Vec<_>, _>>()?;
        drop(connection);
        for (first, last) in tail {
            if last <= after {
                continue;
            }
            if last <= through {
                frontier = frontier.max(last);
            } else {
                partial = Some(partial.map_or(first, |partial| partial.min(first)));
            }
        }
        if let Some(first) = partial {
            self.read_batches(
                BatchSelection {
                    execution,
                    stream,
                    after: after.max(first.saturating_sub(1)),
                    through,
                    start_ns: i64::MIN,
                    end_ns: i64::MAX,
                },
                &[],
                |batch| {
                    frontier = frontier.max(positions(&batch).values().iter().copied().max().unwrap_or(0));
                    Ok(true)
                },
            )?;
        }
        Ok(frontier)
    }
    pub fn read_batches(
        &self, selection: BatchSelection<'_>, columns: &[String], mut read: impl FnMut(RecordBatch) -> Result<bool>,
    ) -> Result<()> {
        let span = tracing::debug_span!("source.read", stream = selection.stream, samples = tracing::field::Empty);
        let _entered = span.enter();
        let mut samples = 0;
        self.ordered_batches(selection, columns, false, |batch, _| {
            samples += batch.num_rows() as u64;
            Ok(if read(batch)? { i64::MIN } else { i64::MAX })
        })?;
        span.record("samples", samples);
        Ok(())
    }
    /// A Selection's Saved Chunks Through `read`, Which Answers the Least Chunk End It Still Wants.
    ///
    /// Forward, chunks come in position order and an answer of `i64::MAX` ends the walk. With `latest`, chunks come
    /// by descending end in catalog pages that begin at the latest end a chunk starting by the selection's end can
    /// reach, and the first chunk ending before the answer ends the walk unread, so an early stop lists and reads only
    /// the chunks it reached, never the stream's history.
    pub(crate) fn ordered_batches(
        &self, selection: BatchSelection<'_>, columns: &[String], latest: bool, mut read: impl FnMut(RecordBatch, i64) -> Result<i64>,
    ) -> Result<()> {
        let connection = self.reader()?;
        let codec = self.codec(&connection, selection.execution, selection.stream)?;
        for column in columns {
            let mut kind = codec.schema.field(1).data_type();
            for component in column.split('.') {
                let DataType::Struct(fields) = kind else {
                    return Err(Error::Data("select a scalar field path from the frozen stream"));
                };
                kind = fields
                    .iter()
                    .find(|f| f.name() == component)
                    .ok_or(Error::Data("declare every projected column in the frozen stream"))?
                    .data_type();
            }
        }
        let Some(file) = self.stream_file(&connection, selection.execution, selection.stream)? else { return Ok(()) };
        let forward = if latest { Vec::new() } else { catalog_chunks(&connection, file, &selection, None)? };
        self.count_listed(forward.len());
        let span: Option<i64> = if latest {
            connection.query_row("SELECT MAX(end_ns-start_ns) FROM arrow_chunks WHERE file=?1", [file], |row| row.get(0))?
        } else {
            None
        };
        drop(connection);
        let keys = if columns.is_empty() {
            match codec.schema.field(1).data_type() {
                DataType::Struct(fields) => fields.iter().map(|f| f.name().clone()).collect(),
                _ => return Err(Error::Corrupt("values layout differs")),
            }
        } else {
            columns.iter().map(|key| key.split('.').next().unwrap().to_owned()).collect::<Vec<_>>()
        };
        let maximum = self.settings.query_bytes.get();
        let path = self.database.parent().ok_or(Error::Data("select a valid storage root"))?.join(format!("telemetry/stream-{file}.arrow"));
        let mut projections = BTreeMap::<i64, ipc::Projection>::new();
        let mut handle = None;
        let mut saved = |chunk: &Chunk| -> Result<RecordBatch> {
            self.check_read()?;
            let projection = match projections.entry(chunk.schema) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let schema: Vec<u8> = self
                        .reader()?
                        .prepare_cached("SELECT data FROM arrow_schemas WHERE id=?1")?
                        .query_row([chunk.schema], |row| row.get(0))?;
                    entry.insert(ipc::Projection::new(ipc::schema(&schema)?, &layout::METADATA, &keys)?)
                }
            };
            let batch = match &self.sample_reads {
                Some(reads) => reads.batch(self, &path, &mut handle, &chunk.index, projection, maximum)?,
                None => ipc::read_query_batch(opened(&mut handle, &path)?, &chunk.index, projection, maximum)?,
            };
            let batch = layout::adapt(&batch)?;
            // A Chunk Wholly Inside the Selection Needs No Row Filter.
            if chunk.inside {
                return Ok(batch);
            }
            tail(&batch, &selection)
        };
        if !latest {
            for chunk in &forward {
                let batch = saved(chunk)?;
                if batch.num_rows() > 0 && read(batch, chunk.end_ns)? == i64::MAX {
                    return Ok(());
                }
            }
            return Ok(());
        }
        let mut least = i64::MIN;
        let Some(span) = span else { return Ok(()) };
        let mut cursor = (selection.end_ns.saturating_add(span), i64::MAX);
        let mut limit = 4;
        loop {
            let page = catalog_chunks(&*self.reader()?, file, &selection, Some((least, cursor, limit)))?;
            self.count_listed(page.len());
            for chunk in &page {
                if chunk.end_ns < least {
                    return Ok(());
                }
                cursor = (chunk.end_ns, chunk.first);
                let batch = saved(chunk)?;
                if batch.num_rows() > 0 {
                    least = read(batch, chunk.end_ns)?;
                    if least == i64::MAX {
                        return Ok(());
                    }
                }
            }
            if page.len() < limit {
                return Ok(());
            }
            limit = (limit * 2).min(1024);
        }
    }
    fn count_listed(&self, chunks: usize) {
        if let Some(reads) = &self.sample_reads {
            reads.listed.fetch_add(chunks, Ordering::Relaxed);
        }
    }
    pub(crate) fn check_read(&self) -> Result<()> {
        if self.cancelled.as_ref().is_some_and(|flag| flag.load(Ordering::Acquire)) {
            return Err(Error::Data("start a new read after cancelling the query"));
        }
        Ok(())
    }
    pub fn sample_window(&self, window: SampleWindow<'_>) -> Result<Vec<Sample>> {
        let names = if window.streams.is_empty() { self.stream_names(window.execution)? } else { window.streams.to_vec() };
        let mut samples = BTreeMap::new();
        for stream in names {
            let codec = self.codec(&*self.reader()?, window.execution, &stream)?;
            let after = window.after.iter().find(|(name, _)| name == &stream).map_or(0, |(_, after)| *after);
            self.read_batches(
                BatchSelection {
                    execution: window.execution,
                    stream: &stream,
                    after,
                    through: window.through,
                    start_ns: window.start_ns,
                    end_ns: window.end_ns,
                },
                window.fields,
                |batch| {
                    for row in 0..batch.num_rows() {
                        let sample = codec.sample(&stream, &batch, row)?;
                        samples.insert(sample.position, sample);
                        if samples.len() > window.limit.get() {
                            if window.latest {
                                samples.pop_first();
                            } else {
                                samples.pop_last();
                            }
                        }
                    }
                    Ok(window.latest || samples.len() < window.limit.get())
                },
            )?;
        }
        Ok(samples.into_values().collect())
    }
    /// The Last Position of an Execution Storage Saved; Every Sample and Fact Through It Is Readable.
    pub fn accepted_frontier(&self, execution: &str) -> Result<u64> {
        crate::store::saved_position(&*self.reader()?, execution)
    }
    pub(crate) fn all_samples(&self, execution: &str, through: u64) -> Result<Vec<Sample>> {
        self.sample_window(SampleWindow {
            execution,
            streams: &[],
            fields: &[],
            after: &[],
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            latest: false,
            limit: NonZeroUsize::new(usize::MAX).unwrap(),
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// A Selection's Stream File, Opened on Its First Chunk Read From Disk; Later Chunks Share the Handle.
fn opened<'a>(file: &'a mut Option<BufReader<File>>, path: &Path) -> Result<&'a mut BufReader<File>> {
    Ok(match file {
        Some(file) => file,
        None => file.insert(BufReader::new(File::open(path)?)),
    })
}

fn positions(batch: &RecordBatch) -> &UInt64Array {
    let storage = batch.column(0).as_any().downcast_ref::<StructArray>().expect("pending rows keep their storage layout");
    storage.column_by_name("position").unwrap().as_any().downcast_ref::<UInt64Array>().unwrap()
}

/// One Saved Chunk of a Selection: Where It Lies in Its File, Its End, Whether It Lies Wholly Inside the Selection,
/// Its First Position and Its Arrow Schema.
struct Chunk {
    index: BatchIndex,
    end_ns: i64,
    inside: bool,
    first: i64,
    schema: i64,
}

/// A Selection's Saved Chunks: All in Position Order, or One Latest-First `page` of at Most Its Limit Ending at or
/// After Its Least End, Below Its Cursor.
fn catalog_chunks(
    connection: &Connection, file: i64, selection: &BatchSelection<'_>, page: Option<(i64, (i64, i64), usize)>,
) -> Result<Vec<Chunk>> {
    const CHUNKS: &str = "SELECT block,end_ns,first>?2 AND last<=?3 AND start_ns>=?5 AND end_ns<=?4,first,schema FROM arrow_chunks WHERE file=?1 AND last>?2 AND first<=?3 AND start_ns<=?4 AND end_ns>=?5";
    let through = selection.through.min(i64::MAX as u64) as i64;
    let after = selection.after.min(i64::MAX as u64) as i64;
    let chunk = |row: &Row<'_>| {
        Ok(Chunk {
            index: serde_json::from_slice(&row.get::<_, Vec<u8>>(0)?)
                .map_err(|source| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Blob, Box::new(source)))?,
            end_ns: row.get(1)?,
            inside: row.get(2)?,
            first: row.get(3)?,
            schema: row.get(4)?,
        })
    };
    let chunks = match page {
        None => {
            // Chunks Are Disjoint and in Position Order, So the Walk Seeks the Chunk Holding the First Selected Position.
            let mut statement = connection.prepare_cached(&format!(
                "{CHUNKS} AND first>=COALESCE((SELECT MAX(first) FROM arrow_chunks WHERE file=?1 AND first<=?2),0) ORDER BY first"
            ))?;
            statement
                .query_map(params![file, after, through, selection.end_ns, selection.start_ns], chunk)?
                .collect::<result::Result<Vec<_>, _>>()?
        }
        Some((least, (end, first), limit)) => {
            let mut statement = connection
                .prepare_cached(&format!("{CHUNKS} AND end_ns>=?6 AND (end_ns,first)<(?7,?8) ORDER BY end_ns DESC,first DESC LIMIT ?9"))?;
            statement
                .query_map(params![file, after, through, selection.end_ns, selection.start_ns, least, end, first, limit as i64], chunk)?
                .collect::<result::Result<Vec<_>, _>>()?
        }
    };
    Ok(chunks)
}

/// The Rows of One Chunk Inside a Selection's Positions and Source Times.
pub(super) fn tail(batch: &RecordBatch, selection: &BatchSelection<'_>) -> Result<RecordBatch> {
    let storage = batch.column(0).as_any().downcast_ref::<StructArray>().ok_or(Error::Corrupt("metadata layout differs"))?;
    let times = storage.column_by_name("source_ns").unwrap().as_any().downcast_ref::<Int64Array>().unwrap();
    let selected = positions(batch)
        .values()
        .iter()
        .zip(times.values().iter())
        .map(|(position, time)| {
            *position > selection.after && *position <= selection.through && (selection.start_ns..=selection.end_ns).contains(time)
        })
        .collect::<BooleanArray>();
    if selected.true_count() == batch.num_rows() {
        return Ok(batch.clone());
    }
    Ok(filter_record_batch(batch, &selected)?)
}

/* === Tests === */
