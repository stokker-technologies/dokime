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
use rusqlite::{Connection, Row, params};

// Local Imports
use super::catalog;
use crate::ipc::BatchIndex;
use crate::{Error, ReadCancellation, Result, Sample, SampleWindow, Store, ipc};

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

/// Pending Arrow Batches and Their Accepted Positions at One Read's Saved Snapshot.
pub(crate) struct LiveSamples {
    pub(crate) accepted: BTreeMap<String, u64>,
    batches: BTreeMap<(String, String), Vec<RecordBatch>>,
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
    /// Capture Saved and Pending Samples Together Without Flushing or Losing Read Cancellation.
    pub fn live_read_session(&self) -> Result<(Self, ReadCancellation)> {
        let _connection = self.reader()?;
        let (mut session, cancellation) = self.read_session()?;
        // Establish SQLite's Snapshot Before a Flush Can Catalog and Release Its Pending Batches.
        session.lock()?.query_row("SELECT COUNT(*) FROM executions", [], |_| Ok(()))?;
        let intake = self.intake()?;
        session.live_samples = Some(Arc::new(LiveSamples {
            accepted: intake.accepted.clone(),
            batches: intake.pending.iter().map(|(key, pending)| (key.clone(), pending.batches.clone())).collect(),
        }));
        Ok((session, cancellation))
    }

    pub(super) fn pending_batches(&self, execution: &str, stream: &str) -> Result<Vec<RecordBatch>> {
        let key = (execution.to_owned(), stream.to_owned());
        if let Some(samples) = &self.live_samples {
            return Ok(samples.batches.get(&key).cloned().unwrap_or_default());
        }
        if self.cancelled.is_some() {
            return Ok(Vec::new());
        }
        Ok(self.intake()?.pending.get(&key).map(|pending| pending.batches.clone()).unwrap_or_default())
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
        // A File's Batches Are Appended in Position Order, So Only Its Last Two Batches Starting at or Before the Cut Matter:
        // The Newest May Straddle the Cut, and the One Before It Then Ends Below It. Seeking Them Keeps Reads Constant-Time.
        let through = through.min(i64::MAX as u64);
        let (mut saved, mut partial) = (0, None::<u64>);
        let mut files = connection.prepare_cached("SELECT id FROM telemetry_files WHERE execution=?1 AND stream=?2")?;
        let mut tail = connection.prepare_cached(
            "SELECT first_position,last_position FROM telemetry_batches WHERE file=?1 AND first_position<=?2 ORDER BY first_position DESC LIMIT 2",
        )?;
        for file in files.query_map(params![execution, stream], |row| row.get::<_, String>(0))? {
            for batch in
                tail.query_map(params![file?, through as i64], |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)))?
            {
                let (first, last) = batch?;
                if last <= after {
                    continue;
                }
                if last <= through {
                    saved = saved.max(last);
                } else {
                    partial = Some(partial.map_or(first, |partial| partial.min(first)));
                }
            }
        }
        drop((files, tail));
        let pending = self.pending_batches(execution, stream)?;
        let pending = pending
            .iter()
            .flat_map(|batch| positions(batch).values().iter().copied())
            .filter(|position| *position > after && *position <= through)
            .max()
            .unwrap_or(0);
        drop(connection);
        let mut frontier = saved.max(pending);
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
                    let metadata = batch.column(0).as_any().downcast_ref::<StructArray>().unwrap();
                    let positions = metadata.column_by_name("position").unwrap().as_any().downcast_ref::<UInt64Array>().unwrap();
                    frontier = frontier.max(positions.values().iter().copied().max().unwrap_or(0));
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
    /// A Selection's Saved and Pending Chunks Through `read`, Which Answers the Least Chunk End It Still Wants.
    ///
    /// Forward, chunks come in position order and an answer of `i64::MAX` ends the walk. With `latest`, pending chunks
    /// come first, then saved chunks by descending end in catalog pages that begin at the latest end a chunk starting
    /// by the selection's end can reach, and the first chunk ending before the answer ends the walk unread, so an early
    /// stop lists and reads only the chunks it reached, never the stream's history.
    pub(crate) fn ordered_batches(
        &self, selection: BatchSelection<'_>, columns: &[String], latest: bool, mut read: impl FnMut(RecordBatch, i64) -> Result<i64>,
    ) -> Result<()> {
        let connection = self.reader()?;
        let codec = self.codec(&connection, selection.execution, selection.stream)?;
        let id = catalog::identifier(selection.execution, selection.stream, &codec.digest);
        let forward = if latest { Vec::new() } else { catalog_chunks(&connection, &id, &codec.digest, &selection, None)? };
        self.count_listed(forward.len());
        let span: Option<i64> = if latest {
            connection.query_row("SELECT MAX(end_ns-start_ns) FROM telemetry_batches WHERE file=?1", [&id], |row| row.get(0))?
        } else {
            None
        };
        let batches = self.pending_batches(selection.execution, selection.stream)?;
        let tail = batches.iter().map(|batch| tail(batch, &selection)).collect::<Result<Vec<_>>>()?;
        let maximum = self.settings.query_bytes.get();
        drop(connection);
        let keys = if columns.is_empty() {
            match codec.schema.field(1).data_type() {
                DataType::Struct(fields) => fields.iter().map(|f| f.name().clone()).collect(),
                _ => return Err(Error::Corrupt("values layout differs")),
            }
        } else {
            columns.iter().map(|key| key.split('.').next().unwrap().to_owned()).collect::<Vec<_>>()
        };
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
        let projection = ipc::Projection::new(codec.schema.clone(), &["position", "source_ns", "receipt_ns", "sequence"], &keys)?;
        let path = catalog::path(self.database.parent().unwrap(), &id)?;
        let mut pending = Vec::new();
        let rows = self.storage_settings().flush_rows.get();
        let chunks = tail
            .iter()
            .filter(|batch| batch.num_rows() > 0)
            .flat_map(|batch| {
                (0..batch.num_rows()).step_by(rows).map(move |offset| batch.slice(offset, rows.min(batch.num_rows() - offset)))
            })
            .collect::<Vec<_>>();
        for batch in chunks {
            let end_ns = super::writer::span(&batch)?.3;
            let values = batch.column(1).as_any().downcast_ref::<StructArray>().unwrap();
            let selected = values
                .fields()
                .iter()
                .enumerate()
                .filter(|(_, f)| keys.contains(f.name()))
                .map(|(i, f)| (f.clone(), values.column(i).clone()))
                .collect::<Vec<_>>();
            let values =
                if selected.is_empty() { StructArray::new_empty_fields(batch.num_rows(), None) } else { StructArray::from(selected) };
            let batch = RecordBatch::try_from_iter(vec![("_storage", batch.column(0).clone()), ("values", Arc::new(values) as _)])?;
            pending.push((batch, end_ns));
        }
        let mut file = None;
        let mut saved = |index: &BatchIndex, inside: bool| -> Result<RecordBatch> {
            self.check_read()?;
            let batch = match &self.sample_reads {
                Some(reads) => reads.batch(self, &path, &mut file, index, &projection, maximum)?,
                None => ipc::read_query_batch(opened(&mut file, &path)?, index, &projection, maximum)?,
            };
            // A Chunk Wholly Inside the Selection Needs No Row Filter.
            if inside {
                return Ok(batch);
            }
            let storage = batch.column(0).as_any().downcast_ref::<StructArray>().ok_or(Error::Corrupt("metadata layout differs"))?;
            let positions = storage.column_by_name("position").unwrap().as_any().downcast_ref::<UInt64Array>().unwrap();
            let times = storage.column_by_name("source_ns").unwrap().as_any().downcast_ref::<Int64Array>().unwrap();
            let keep = BooleanArray::from_iter((0..batch.num_rows()).map(|row| {
                Some(
                    positions.value(row) > selection.after
                        && positions.value(row) <= selection.through
                        && times.value(row) >= selection.start_ns
                        && times.value(row) <= selection.end_ns,
                )
            }));
            Ok(filter_record_batch(&batch, &keep)?)
        };
        if !latest {
            for (index, end_ns, inside, _) in forward {
                let batch = saved(&index, inside)?;
                if batch.num_rows() > 0 && read(batch, end_ns)? == i64::MAX {
                    return Ok(());
                }
            }
            for (batch, end_ns) in pending {
                self.check_read()?;
                if read(batch, end_ns)? == i64::MAX {
                    break;
                }
            }
            return Ok(());
        }
        let mut least = i64::MIN;
        for (batch, _) in pending {
            self.check_read()?;
            least = read(batch, i64::MAX)?;
            if least == i64::MAX {
                return Ok(());
            }
        }
        let Some(span) = span else { return Ok(()) };
        let mut cursor = (selection.end_ns.saturating_add(span), i64::MAX);
        let mut limit = 4;
        loop {
            let page = catalog_chunks(&*self.reader()?, &id, &codec.digest, &selection, Some((least, cursor, limit)))?;
            self.count_listed(page.len());
            for (index, end_ns, inside, first) in &page {
                if *end_ns < least {
                    return Ok(());
                }
                cursor = (*end_ns, *first);
                let batch = saved(index, *inside)?;
                if batch.num_rows() > 0 {
                    least = read(batch, *end_ns)?;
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
    pub fn live_sample_window(&self, mut window: SampleWindow<'_>) -> Result<Vec<Sample>> {
        window.through = self.accepted_frontier(window.execution)?;
        self.sample_window(window)
    }
    pub fn accepted_frontier(&self, execution: &str) -> Result<u64> {
        self.accepted_position(&*self.reader()?, execution)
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

/// The Accepted Rows of One Pending Batch Inside a Selection's Positions and Source Times.
/// A Selection's Saved Chunks With Their End, Whether They Lie Wholly Inside It, and Their First Position: All in
/// Position Order, or One Latest-First `page` of at Most Its Limit Ending at or After Its Least End, Below Its Cursor.
fn catalog_chunks(
    connection: &Connection, id: &str, digest: &[u8], selection: &BatchSelection<'_>, page: Option<(i64, (i64, i64), usize)>,
) -> Result<Vec<(BatchIndex, i64, bool, i64)>> {
    const CHUNKS: &str = "SELECT b.offset,b.metadata_bytes,b.body_bytes,b.rows,b.sha256,b.end_ns,b.first_position>?3 AND b.last_position<=?4 AND b.start_ns>=?6 AND b.end_ns<=?5,b.first_position FROM telemetry_batches b JOIN telemetry_files f ON f.id=b.file WHERE b.file=?1 AND f.schema_hash=?2 AND b.last_position>?3 AND b.first_position<=?4 AND b.start_ns<=?5 AND b.end_ns>=?6";
    let through = selection.through.min(i64::MAX as u64) as i64;
    let chunk = |row: &Row<'_>| Ok((catalog::index(row)?, row.get::<_, i64>(5)?, row.get::<_, bool>(6)?, row.get::<_, i64>(7)?));
    let chunks = match page {
        None => {
            let mut statement = connection.prepare_cached(&format!("{CHUNKS} ORDER BY b.first_position"))?;
            statement
                .query_map(params![id, digest, selection.after as i64, through, selection.end_ns, selection.start_ns], chunk)?
                .collect::<result::Result<Vec<_>, _>>()?
        }
        Some((least, (end, first), limit)) => {
            let mut statement = connection.prepare_cached(&format!(
                "{CHUNKS} AND b.end_ns>=?7 AND (b.end_ns,b.first_position)<(?8,?9) ORDER BY b.end_ns DESC,b.first_position DESC LIMIT ?10"
            ))?;
            statement
                .query_map(
                    params![
                        id,
                        digest,
                        selection.after as i64,
                        through,
                        selection.end_ns,
                        selection.start_ns,
                        least,
                        end,
                        first,
                        limit as i64
                    ],
                    chunk,
                )?
                .collect::<result::Result<Vec<_>, _>>()?
        }
    };
    Ok(chunks)
}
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
