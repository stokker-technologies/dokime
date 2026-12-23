/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{collections::BTreeSet, io::Cursor, result};

// Third Party Imports
use arrow_array::{Array, Float64Array, RecordBatch, StringArray, TimestampNanosecondArray, UInt64Array};
use arrow_ipc::{reader::StreamReader, writer::StreamWriter};
use arrow_schema::SchemaRef;
use harmos_query::columnar::{self, ColumnKind, ColumnSource, ScanEvidence};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

// Local Imports
use super::*;
use crate::ipc::{BatchIndex, Projection};

/* === Constants === */

/// The Most Bytes a Chunk Grows To. A Fast Stream Fills Its Rows in Half of This; a Slow One Writes a Message per Row,
/// so This Keeps the Messages Every Read of Its Open Chunk Searches in the Thousands.
const GROWTH_BYTES: u64 = 8 * 1024 * 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// A Stream Scan's Next Two Chunks: One Scope's Files Hold Disjoint Chunks in Position Order, and Chunks Wholly Outside
/// the Time Bounds Are Skipped Without a Page Each.
const CHUNKS: &str = "SELECT c.id,c.first,c.last,c.rows FROM arrow_chunks c JOIN storage_stream_files f ON f.id=c.file \
    WHERE c.source=?1 AND c.last>?2 AND c.first<=?3 AND (?4 IS NULL OR f.scope=?4) \
    AND (?5 IS NULL OR c.end_ns IS NULL OR c.end_ns>=?5) AND (?6 IS NULL OR c.start_ns IS NULL OR c.start_ns<?6) ORDER BY c.last LIMIT 2";

/// Seek the First Page of a Sliding Window by File and End Time. Subsequent Pages Seek by Position.
const TIMED_CHUNKS: &str = "SELECT id,first,last,rows FROM arrow_chunks INDEXED BY arrow_file_end \
    WHERE file=(SELECT id FROM storage_stream_files WHERE source=?1 AND scope=?4) AND last>?2 AND first<=?3 \
    AND end_ns>=?5 AND start_ns<?6 ORDER BY last LIMIT 2";

/// An Unscoped Page's End: the Nearest End of a Chunk Holding Rows After the Page Start.
const WINDOW_END: &str = "SELECT min(last) FROM arrow_chunks WHERE source=?1 AND last>?2 AND first<=?3 \
    AND (?4 IS NULL OR end_ns IS NULL OR end_ns>=?4) AND (?5 IS NULL OR start_ns IS NULL OR start_ns<?5)";

/// Every Chunk Holding Rows of an Unscoped Page.
const WINDOW: &str = "SELECT id,first,last,rows FROM arrow_chunks WHERE source=?1 AND last>?2 AND first<=?3 \
    AND (?4 IS NULL OR end_ns IS NULL OR end_ns>=?4) AND (?5 IS NULL OR start_ns IS NULL OR start_ns<?5) ORDER BY first";

/// Whether Any Chunk Holds Rows After an Unscoped Page.
const LATER: &str = "SELECT EXISTS(SELECT 1 FROM arrow_chunks WHERE source=?1 AND last>?2 AND first<=?3 \
    AND (?4 IS NULL OR end_ns IS NULL OR end_ns>=?4) AND (?5 IS NULL OR start_ns IS NULL OR start_ns<?5))";

/// Maintain a Row-Backed Source's Secondary Indexes. Records and Objects Live Only as Rows; Scans Build Arrow From Them.
pub(super) fn index(connection: &Connection, source: &ColumnSource, batch: &RecordBatch) -> Result<()> {
    if batch.num_rows() == 0 {
        return Ok(());
    }
    super::index::maintain(connection, source, &columnar::flatten(batch)?)
}

/// Store a Stream Batch as Arrow Chunks.
pub(super) fn store(
    connection: &Connection, files: &mut super::streams::Files, source: &ColumnSource, batch: &RecordBatch, settings: BackendSettings,
) -> Result<()> {
    let flat = columnar::flatten(batch)?;
    if batch.num_rows() == 0 {
        return Ok(());
    }
    if positions(&flat)?.values().windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(invalid("Write Arrow: Positions Must Increase"));
    }
    // Keep Each Physical Chunk Within One Scope for Reclamation.
    let scopes =
        flat.column_by_name("_storage.scope").and_then(|column| column.as_any().downcast_ref::<StringArray>()).ok_or_else(incompatible)?;
    let scope = |row| (!scopes.is_null(row)).then(|| scopes.value(row));
    let mut pending = Vec::new();
    let mut first = 0;
    for row in 1..batch.num_rows() {
        if scope(row) != scope(row - 1) {
            pending.push(first..row);
            first = row;
        }
    }
    pending.push(first..batch.num_rows());
    for range in pending {
        for part in split(&batch.slice(range.start, range.len()), settings)? {
            store_chunk(connection, files, source, &part, settings)?;
        }
    }
    Ok(())
}

/// Split One Scope's Rows Into Parts Within the Chunk Row and Byte Limits.
fn split(batch: &RecordBatch, settings: BackendSettings) -> Result<Vec<RecordBatch>> {
    let mut parts = Vec::new();
    let mut pending = Vec::new();
    pending.push(0..batch.num_rows());
    while let Some(range) = pending.pop() {
        let part = batch.slice(range.start, range.len());
        if part.num_rows() > settings.chunk_rows.get() || bytes(&part) > settings.chunk_bytes.get() {
            if range.len() == 1 {
                return Err(exhausted());
            }
            let middle = range.start + range.len() / 2;
            pending.push(middle..range.end);
            pending.push(range.start..middle);
            continue;
        }
        parts.push(part);
    }
    Ok(parts)
}

/// Store One Part: Its Bytes Go Straight to Its Stream File, Written Once, and It Joins the File's Last Chunk While
/// That Chunk Has Room, So the Catalog Holds Few Chunks Without Rewriting Any Row.
fn store_chunk(
    connection: &Connection, files: &mut super::streams::Files, source: &ColumnSource, batch: &RecordBatch, settings: BackendSettings,
) -> Result<()> {
    let flat = columnar::flatten(batch)?;
    let positions = positions(&flat)?;
    let (first, last) = (positions.value(0), positions.value(batch.num_rows() - 1));
    let scope = flat
        .column_by_name("_storage.scope")
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .and_then(|scopes| (!scopes.is_null(0)).then(|| scopes.value(0).to_owned()));
    let samples = source.schema.id.as_str().starts_with(crate::telemetry::layout::PREFIX);
    let key = text(source)?;
    let file = files.file(connection, &key, scope.as_deref(), batch.schema())?;
    // Sample Writes Advance Their File's Previews Before They Join the Catalog.
    if samples {
        files.advance_previews(connection, file, batch, last)?;
    }
    super::index::maintain(connection, source, &flat)?;
    // The Catalog Keeps Each Distinct Arrow Schema Once.
    let schema = ipc(&RecordBatch::new_empty(batch.schema()))?;
    connection.execute("INSERT OR IGNORE INTO arrow_schemas(data) VALUES(?1)", [&schema]).map_err(db)?;
    let schema: i64 = connection.query_row("SELECT id FROM arrow_schemas WHERE data=?1", [&schema], |row| row.get(0)).map_err(db)?;
    let encoded = encode_batch(batch)?;
    let times = flat
        .column_by_name("_storage.source_time")
        .and_then(|column| column.as_any().downcast_ref::<TimestampNanosecondArray>())
        .map_or((None, None), |times| (times.iter().flatten().min(), times.iter().flatten().max()));
    let mut columns = Columns::of(&flat);
    let open = connection
        .prepare_cached("SELECT id,rows,schema,offset,end,hash,columns FROM arrow_chunks WHERE file=?1 ORDER BY first DESC LIMIT 1")
        .map_err(db)?
        .query_row([file], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                size(row, 1)?,
                row.get::<_, i64>(2)?,
                unsigned(row, 3)?,
                unsigned(row, 4)?,
                row.get::<_, Vec<u8>>(5)?,
                row.get::<_, Vec<u8>>(6)?,
            ))
        })
        .optional()
        .map_err(db)?;
    let (_, index) = files.append(connection, &key, scope.as_deref(), batch.schema(), &encoded)?;
    let end = index.end().map_err(product)?;
    // A Chunk Grows Across Commits. Keep Each Message Independently Seekable and Verifiable.
    let index_batch = |chunk: i64| -> Result<()> {
        connection
            .prepare_cached("INSERT INTO arrow_batches VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)")
            .map_err(db)?
            .execute(params![
                chunk,
                integer(first)?,
                integer(last)?,
                times.0,
                times.1,
                integer(index.offset)?,
                index.metadata_bytes,
                integer(index.body_bytes)?,
                integer(index.rows)?,
                index.sha256
            ])
            .map_err(db)?;
        Ok(())
    };
    if let Some((chunk, rows, stored, offset, ended, hash, existing)) = open {
        let fits = stored == schema
            && ended == index.offset
            && rows + batch.num_rows() <= settings.chunk_rows.get()
            && end - offset <= GROWTH_BYTES;
        if fits {
            columns.join(decode(&existing)?);
            connection
                .execute(
                    "UPDATE arrow_chunks SET last=?2,rows=rows+?3,start_ns=min(coalesce(start_ns,?4),coalesce(?4,start_ns)),\
                     end_ns=max(coalesce(end_ns,?5),coalesce(?5,end_ns)),end=?6,hash=?7,columns=?8 WHERE id=?1",
                    params![
                        chunk,
                        integer(last)?,
                        batch.num_rows() as i64,
                        times.0,
                        times.1,
                        integer(end)?,
                        encoded.extend_hash(Some(&hash)).map_err(product)?,
                        encode(&columns)?
                    ],
                )
                .map_err(db)?;
            return index_batch(chunk);
        }
        // The Last Chunk Is Full: It Never Changes Again, So Its Preview Pyramids Build Now.
        if samples {
            let batch = read_samples(connection, files.root(), chunk)?;
            files.preview_chunk(chunk, &batch);
        }
    }
    connection
        .execute(
            "INSERT INTO arrow_chunks(source,first,last,rows,schema,file,start_ns,end_ns,offset,end,hash,columns) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                key,
                integer(first)?,
                integer(last)?,
                batch.num_rows() as i64,
                schema,
                file,
                times.0,
                times.1,
                integer(index.offset)?,
                integer(end)?,
                encoded.extend_hash(None).map_err(product)?,
                encode(&columns)?
            ],
        )
        .map_err(db)?;
    index_batch(connection.last_insert_rowid())
}

/// Each Column's Stored Bytes and Finite Value Range Across One Chunk, Kept in Its Catalog Row for Scan Pruning and Budgets.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Columns(std::collections::BTreeMap<String, Column>);

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Column {
    bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimum: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    maximum: Option<f64>,
}

impl Columns {
    fn of(flat: &RecordBatch) -> Self {
        Self(
            flat.schema()
                .fields()
                .iter()
                .zip(flat.columns())
                .map(|(field, column)| {
                    // Predicates Prune Chunks by Their Finite Float Bounds; Other Columns Keep Only Their Size.
                    let range = column.as_any().downcast_ref::<Float64Array>().and_then(|column| {
                        column.iter().flatten().filter(|value| value.is_finite()).fold(None, |range, value| match range {
                            None => Some((value, value)),
                            Some((minimum, maximum)) => Some((f64::min(minimum, value), f64::max(maximum, value))),
                        })
                    });
                    let column = Column {
                        bytes: bytes_of(column.as_ref()),
                        minimum: range.map(|range| range.0),
                        maximum: range.map(|range| range.1),
                    };
                    (field.name().clone(), column)
                })
                .collect(),
        )
    }

    /// Widen These Columns by an Earlier Part of the Same Chunk.
    fn join(&mut self, earlier: Self) {
        for (name, earlier) in earlier.0 {
            let column = self.0.entry(name).or_default();
            column.bytes += earlier.bytes;
            column.minimum = column.minimum.into_iter().chain(earlier.minimum).reduce(f64::min);
            column.maximum = column.maximum.into_iter().chain(earlier.maximum).reduce(f64::max);
        }
    }

    fn get(&self, name: &str) -> Result<&Column> {
        self.0.get(name).ok_or_else(|| invalid("requested column is unavailable"))
    }
}

fn encode_batch(batch: &RecordBatch) -> Result<crate::ipc::Encoded> {
    crate::ipc::encode(&batch.schema(), batch).map_err(product)
}

/// The Bytes a Batch's Rows Hold, Counting Only the Selected Part of Sliced Buffers.
fn bytes(batch: &RecordBatch) -> usize {
    batch.columns().iter().map(|column| bytes_of(column.as_ref())).sum()
}

fn bytes_of(column: &dyn Array) -> usize {
    column.to_data().get_slice_memory_size().unwrap_or_else(|_| column.get_array_memory_size())
}

/// A Page May Start Inside a Growing Chunk, or Cut It by Source Time. Only Matching
/// Messages Need Decoding. Exact Row Tests Still Run After Projection.
fn messages(
    connection: &Connection, chunk: i64, after: u64, through: u64, lower: Option<i64>, upper: Option<i64>,
) -> Result<Vec<BatchIndex>> {
    connection
        .prepare_cached(
            "SELECT offset,metadata,body,rows,digest FROM arrow_batches WHERE chunk=?1 AND last>?2 AND first<=?3
         AND (?4 IS NULL OR end_ns IS NULL OR end_ns>=?4) AND (?5 IS NULL OR start_ns IS NULL OR start_ns<?5) ORDER BY last",
        )
        .map_err(db)?
        .query_map(params![chunk, integer(after)?, integer(through)?, lower, upper], |row| {
            Ok(BatchIndex {
                offset: unsigned(row, 0)?,
                metadata_bytes: row.get(1)?,
                body_bytes: unsigned(row, 2)?,
                rows: unsigned(row, 3)?,
                sha256: row.get(4)?,
            })
        })
        .map_err(db)?
        .collect::<rusqlite::Result<_>>()
        .map_err(db)
}

/// Read One Chunk's Projected Columns From Its Stream File.
fn load(
    connection: &Connection, root: &std::path::Path, chunk: i64, select: impl FnOnce(SchemaRef) -> Result<Projection>, maximum: usize,
    selected: Option<&[BatchIndex]>,
) -> Result<RecordBatch> {
    let (schema, file, offset, end, hash): (Vec<u8>, i64, u64, u64, Vec<u8>) = connection
        .query_row(
            "SELECT s.data,c.file,c.offset,c.end,c.hash FROM arrow_chunks c JOIN arrow_schemas s ON s.id=c.schema WHERE c.id=?1",
            [chunk],
            |row| Ok((row.get(0)?, row.get(1)?, unsigned(row, 2)?, unsigned(row, 3)?, row.get(4)?)),
        )
        .map_err(db)?;
    let projection = select(from_ipc(&schema)?.schema())?;
    super::streams::read(root, file, (offset, end, &hash), &projection, maximum, selected)
}

pub(super) fn read_chunk(state: &State, chunk: i64, metadata: &[&str], values: &[String], maximum: usize) -> Result<RecordBatch> {
    load(&state.connection, state.streams.root(), chunk, |schema| Projection::new(schema, metadata, values).map_err(product), maximum, None)
}

/// Every Metadata Column a Sample Read Needs and Every Payload Field of One Stored Sample Chunk.
pub(super) fn read_samples(connection: &Connection, root: &std::path::Path, chunk: i64) -> Result<RecordBatch> {
    let select = |schema: SchemaRef| {
        let values = match schema.field_with_name("payload").map(|field| field.data_type()) {
            Ok(arrow_schema::DataType::Struct(fields)) => fields.iter().map(|field| field.name().clone()).collect::<Vec<_>>(),
            _ => return Err(incompatible()),
        };
        Projection::new(schema, &crate::telemetry::layout::METADATA, &values).map_err(product)
    };
    load(connection, root, chunk, select, usize::MAX, None)
}

fn product(source: crate::Error) -> Error {
    Error::backend("Process Arrow Chunk", BackendFailure::Corrupt, source)
}

pub(super) fn scan(state: &State, snapshot: &BackendSnapshot, read: &ArrowScan, cancel: &Cancellation, history: bool) -> Result<ArrowPage> {
    cancel.check()?;
    // One Read Transaction Sees a Page's Chunks Whole; a Merge Committing Between Its Statements Would Delete Them.
    // An Index Build Already Scans Inside Its Own Transaction.
    let _page = state
        .connection
        .is_autocommit()
        .then(|| Transaction::new_unchecked(&state.connection, TransactionBehavior::Deferred))
        .transpose()
        .map_err(db)?;
    state.snapshot(snapshot)?;
    let after = read.position(snapshot)?;
    let schema = match rows::find_schema(&state.connection, &read.source.schema, snapshot.at.sequence)? {
        Some(schema) => schema,
        None => {
            let definition = state
                .catalog
                .definitions()
                .iter()
                .find(|definition| definition.schema().is_ok_and(|key| key == read.source.schema))
                .ok_or_else(|| invalid("schema is unavailable at requested cut"))?;
            let graph = definition.graph(&Default::default())?;
            let position = StorageCursor {
                history: state.history.clone(),
                sequence: 0,
            };
            StorageSchema::new(position, read.source.schema.clone(), Arc::new(graph))
        }
    };
    let empty = columnar::empty(&schema, read.source.kind)?;
    let scope = super::snapshots::read(state, snapshot)?.scope;
    let mut required = read.required_columns();
    if scope.is_some() && !required.iter().any(|name| name == "_storage.scope") {
        required.push("_storage.scope".into());
    }
    for name in &required {
        if empty.column_by_name(name).is_none() {
            return Err(invalid("requested column is unavailable"));
        }
    }
    if let Some(predicate) = &read.predicate {
        let column = empty.column_by_name(&predicate.column).ok_or_else(|| invalid("Select an Available Predicate Column"))?;
        predicate.validate_type(column.data_type())?;
    }
    if read.source.kind != ColumnKind::Stream {
        return scan_rows(state, snapshot, read, cancel, history, &schema, &empty, scope, required);
    }
    let source = text(&read.source)?;
    // Chunks Never Span Scopes, So a Scoped Snapshot or Scan Reads Only That Scope's Stream Files.
    let selected = read.scope.as_ref().map(|scope| scope.as_str().to_owned());
    if scope.is_some() && selected.is_some() && scope != selected {
        return columnar::finish_page(
            snapshot,
            read,
            &empty,
            ScanEvidence {
                complete: true,
                bytes: 0,
                columns: Vec::new(),
                payload_rows: 0,
            },
            cancel,
        )
        .map_err(Into::into);
    }
    let files = scope.clone().or(selected);
    let (lower_ns, upper_ns) = read.time.as_ref().map_or((None, None), |time| (Some(time.lower_ns), Some(time.upper_ns)));
    let timed = files.is_some() && after == 0 && read.time.as_ref().is_some_and(|time| time.column == "_storage.source_time");
    let chunks = state
        .connection
        .prepare_cached(if timed { TIMED_CHUNKS } else { CHUNKS })
        .map_err(db)?
        .query_map(params![source, integer(after)?, integer(snapshot.at.sequence)?, files, lower_ns, upper_ns], |row| {
            Ok((row.get::<_, i64>(0)?, unsigned(row, 1)?, unsigned(row, 2)?, size(row, 3)?))
        })
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    let Some(&(_, _, last, _)) = chunks.first() else {
        return Ok(columnar::finish_page(
            snapshot,
            read,
            &empty,
            ScanEvidence {
                complete: true,
                bytes: 0,
                columns: Vec::new(),
                payload_rows: 0,
            },
            cancel,
        )?);
    };
    // One Scope's Chunks Are Disjoint, So a Scoped Page Reads One Chunk. Other Scopes' Chunks Grow Over the Same
    // Positions, So an Unscoped Page Covers Positions Up to the Nearest Chunk End and Reads Every Chunk Reaching Into Them.
    let (upper, window, complete) = if files.is_some() {
        (last, chunks[..1].to_vec(), last >= snapshot.at.sequence || chunks.len() < 2)
    } else {
        let bounds = params![source, integer(after)?, integer(snapshot.at.sequence)?, lower_ns, upper_ns];
        let upper: u64 = state.connection.prepare_cached(WINDOW_END).map_err(db)?.query_row(bounds, |row| unsigned(row, 0)).map_err(db)?;
        let window = state
            .connection
            .prepare_cached(WINDOW)
            .map_err(db)?
            .query_map(params![source, integer(after)?, integer(upper)?, lower_ns, upper_ns], |row| {
                Ok((row.get::<_, i64>(0)?, unsigned(row, 1)?, unsigned(row, 2)?, size(row, 3)?))
            })
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let later: bool = state
            .connection
            .prepare_cached(LATER)
            .map_err(db)?
            .query_row(params![source, integer(upper)?, integer(snapshot.at.sequence)?, lower_ns, upper_ns], |row| row.get(0))
            .map_err(db)?;
        (upper, window, upper >= snapshot.at.sequence || !later)
    };
    let metadata = required.iter().filter_map(|name| name.strip_prefix("_storage.")).collect::<Vec<_>>();
    let payload = required
        .iter()
        .filter_map(|name| name.strip_prefix("payload.").map(|path| path.split('.').next().unwrap().to_owned()))
        .collect::<Vec<_>>();
    let (mut batches, mut bytes_read, mut count) = (Vec::new(), 0usize, 0usize);
    for (chunk, first, last, rows) in window {
        let visible = compound::visible_samples(&state.connection, chunk, snapshot.at.sequence)?;
        let columns: Columns = decode(
            &state
                .connection
                .query_row("SELECT columns FROM arrow_chunks WHERE id=?1", [chunk], |row| row.get::<_, Vec<u8>>(0))
                .map_err(db)?,
        )?;
        let pruned = read.predicate.as_ref().is_some_and(|predicate| {
            columns.0.get(&predicate.column).is_some_and(|column| {
                predicate.lower.zip(column.maximum).is_some_and(|(lower, maximum)| maximum < lower)
                    || predicate.upper.zip(column.minimum).is_some_and(|(upper, minimum)| minimum >= upper)
            })
        });
        if pruned {
            continue;
        }
        let selected = if after >= first || upper.min(snapshot.at.sequence) < last || read.time.is_some() {
            let indices = messages(&state.connection, chunk, after, upper.min(snapshot.at.sequence), lower_ns, upper_ns)?;
            if indices.is_empty() {
                continue;
            }
            Some(indices)
        } else {
            None
        };
        let decoded = selected.as_ref().map_or(rows, |indices| indices.iter().map(|index| index.rows as usize).sum());
        count += decoded;
        if count > read.work.rows.get() {
            return Err(exhausted());
        }
        let chunk_bytes = required.iter().try_fold(0usize, |bytes, name| Ok::<_, Error>(bytes.saturating_add(columns.get(name)?.bytes)))?;
        bytes_read = bytes_read.saturating_add(chunk_bytes);
        if bytes_read.saturating_mul(4) > read.work.bytes.get() {
            return Err(exhausted());
        }
        let batch = if decoded == rows {
            read_chunk(state, chunk, &metadata, &payload, read.work.bytes.get())?
        } else {
            let select = |schema| Projection::new(schema, &metadata, &payload).map_err(product);
            load(&state.connection, state.streams.root(), chunk, select, read.work.bytes.get(), selected.as_deref())?
        };
        let batch = columnar::flatten(&batch)?;
        let projected = if decoded == rows { chunk_bytes } else { bytes(&batch) };
        {
            // Concurrent Readers Share These Counters; Hold Them Only to Add.
            let mut counters = state.work();
            counters.source_rows += batch.num_rows() as u64;
            counters.source_bytes += projected as u64;
            counters.decoded_chunks += 1;
        }
        if bytes_read.saturating_add(batch.get_array_memory_size().saturating_mul(3)) > read.work.bytes.get() {
            return Err(exhausted());
        }
        let scopes = batch.column_by_name("_storage.scope").and_then(|column| column.as_any().downcast_ref::<StringArray>());
        let mut indices = Vec::new();
        for (index, position) in positions(&batch)?.values().iter().enumerate() {
            // A Grown Chunk Can Hold Rows a Page Before This One Already Returned, and Rows Past This Page.
            if *position > after
                && *position <= upper
                && visible.contains(position)
                && scope.as_ref().is_none_or(|scope| scopes.is_some_and(|scopes| !scopes.is_null(index) && scopes.value(index) == scope))
            {
                indices.push(index as u64);
            }
        }
        batches.push(if indices.len() < batch.num_rows() { columnar::take(&batch, &indices)? } else { batch });
    }
    let batch = match batches.len() {
        // Batch Pruning Can Leave a Gap Inside a Chunk. The Empty Schema Is Already Flat.
        0 => empty,
        1 => batches.pop().unwrap(),
        _ => {
            let joined = arrow_select::concat::concat_batches(&batches[0].schema(), &batches)
                .map_err(|source| Error::backend("Join Arrow Chunks", BackendFailure::Corrupt, source))?;
            let positions = positions(&joined)?;
            let mut order = (0..joined.num_rows() as u64).collect::<Vec<_>>();
            order.sort_unstable_by_key(|index| positions.value(*index as usize));
            columnar::take(&joined, &order)?
        }
    };
    let final_position = positions(&batch)?.values().iter().copied().filter(|position| *position <= snapshot.at.sequence).max();
    let mut page = columnar::finish_page(
        snapshot,
        read,
        &batch,
        ScanEvidence {
            complete,
            bytes: bytes_read,
            columns: required,
            payload_rows: if payload.is_empty() { 0 } else { count },
        },
        cancel,
    )?;
    if let Some(next) = &mut page.next
        && final_position.is_none_or(|position| next.position >= position)
    {
        next.position = upper.min(snapshot.at.sequence);
    }
    Ok(page)
}

/// Scan Records or Objects Straight From Their Rows, Building One Arrow Page at Read Time.
#[allow(clippy::too_many_arguments)]
fn scan_rows(
    state: &State, snapshot: &BackendSnapshot, read: &ArrowScan, cancel: &Cancellation, history: bool, schema: &StorageSchema,
    empty: &RecordBatch, scope: Option<String>, required: Vec<String>,
) -> Result<ArrowPage> {
    let objects = read.source.kind == ColumnKind::Objects;
    let key = text(&read.source.schema)?;
    let at = snapshot.at.sequence;
    // Fetch About One Output Page at a Time, Up to One Chunk of Rows, So Small Pages Never Re-Read a Whole Chunk.
    let budget = state.settings.chunk_rows.get().min(read.work.rows.get());
    let wanted = read.limits.rows.get().min(budget);
    // An Object Key Prefix Seeks Through the Item Index, So a Prefix Read Never Decodes Other Objects.
    let prefix = read
        .predicate
        .as_ref()
        .filter(|predicate| objects && predicate.column == "_storage.item")
        .and_then(|predicate| predicate.prefix.clone());
    let upper = prefix.as_deref().and_then(successor);
    // Planned by Position, a Prefix Read Walks Every Object of the Schema; It Seeks the Item Index Instead.
    let mut query = state
        .connection
        .prepare_cached(if prefix.is_some() {
            "SELECT position,scope,item,stream,time_ns,data FROM storage_rows INDEXED BY storage_object_item WHERE kind=1 AND ?1=1
             AND schema_key=?2 AND position>?3 AND position<=?4 AND (?5 IS NULL OR scope=?5) AND item>=?6 AND (?7 IS NULL OR item<?7)
             ORDER BY position LIMIT ?8"
        } else {
            "SELECT position,scope,item,stream,time_ns,data FROM storage_rows WHERE kind=?1 AND schema_key=?2 AND position>?3 AND position<=?4
             AND (?5 IS NULL OR scope=?5) AND (?6 IS NULL OR item>=?6) AND (?7 IS NULL OR item<?7) ORDER BY position LIMIT ?8"
        })
        .map_err(db)?;
    let mut current = state
        .connection
        .prepare_cached(
            "SELECT position FROM storage_rows WHERE kind=1 AND schema_key=?1 AND position>=?3 AND position<=?4
             AND position=(SELECT max(o.position) FROM storage_rows o WHERE o.kind=1 AND o.schema_key=?1 AND o.item=storage_rows.item AND o.position<=?2)",
        )
        .map_err(db)?;
    let (mut rows, mut fetched, mut bytes_read, mut cursor, mut complete) = (Vec::new(), 0, 0usize, read.position(snapshot)?, false);
    while !complete && rows.len() < wanted && fetched < budget {
        cancel.check()?;
        let request = (wanted - rows.len()).min(budget - fetched);
        let mut page = query
            .query_map(
                params![if objects { 1 } else { 2 }, key, integer(cursor)?, integer(at)?, scope, prefix, upper, request as i64],
                |row| {
                    Ok((
                        unsigned(row, 0)?,
                        if objects {
                            Row::Object(row.get(5)?)
                        } else {
                            Row::Record(rows::record(&state.history, &read.source.schema, row))
                        },
                    ))
                },
            )
            .map_err(db)?
            .collect::<result::Result<Vec<_>, _>>()
            .map_err(db)?;
        complete = page.len() < request;
        // A Page Ends Before the Row Whose Decoded Size Would Pass the Work Budget; Its First Row Always Fits, So Large
        // Rows Shorten Pages Instead of Failing the Read.
        let mut kept = 0;
        for row in &page {
            let bytes = bytes_read.saturating_add(row.1.size());
            if fetched + kept > 0 && bytes.saturating_mul(4) > read.work.bytes.get() {
                break;
            }
            bytes_read = bytes;
            kept += 1;
        }
        let full = kept < page.len();
        page.truncate(kept);
        complete &= !full;
        let (Some(first), Some(last)) = (page.first().map(|row| row.0), page.last().map(|row| row.0)) else {
            break;
        };
        fetched += page.len();
        let visible = super::compound::visible_positions(&state.connection, &read.source, first, last, at)?;
        // Only Each Object's Revision Current at the Cut Is Visible.
        let latest = (objects && !history)
            .then(|| {
                current
                    .query_map(params![key, integer(at)?, integer(first)?, integer(last)?], |row| unsigned(row, 0))
                    .map_err(db)?
                    .collect::<result::Result<BTreeSet<_>, _>>()
                    .map_err(db)
            })
            .transpose()?;
        rows.extend(
            page.into_iter()
                .filter(|(position, _)| visible.contains(position) && latest.as_ref().is_none_or(|latest| latest.contains(position))),
        );
        cursor = last;
        if full {
            break;
        }
    }
    let batch = if rows.is_empty() {
        empty.clone()
    } else if objects {
        let values = rows
            .into_iter()
            .map(|(_, row)| match row {
                Row::Object(data) => decode::<ObjectEntry>(&data),
                Row::Record(_) => Err(incompatible()),
            })
            .collect::<Result<Vec<_>>>()?;
        columnar::flatten(&harmos_query::source::objects(schema, &values)?)?
    } else {
        let values = rows
            .into_iter()
            .map(|(_, row)| match row {
                Row::Record(record) => record,
                Row::Object(_) => Err(incompatible()),
            })
            .collect::<Result<Vec<_>>>()?;
        columnar::flatten(&harmos_query::source::records(schema, values.iter())?)?
    };
    let mut counters = state.work();
    counters.source_rows += fetched as u64;
    counters.source_bytes += bytes_read as u64;
    drop(counters);
    if batch.num_rows() > 1 && bytes_read.saturating_add(batch.get_array_memory_size().saturating_mul(3)) > read.work.bytes.get() {
        return Err(exhausted());
    }
    let payload_rows = if required.iter().any(|name| name.starts_with("payload.")) { batch.num_rows() } else { 0 };
    let evidence = ScanEvidence {
        complete,
        bytes: bytes_read,
        columns: required,
        payload_rows,
    };
    let final_position = positions(&batch)?.values().iter().copied().max();
    let mut page = columnar::finish_page(snapshot, read, &batch, evidence, cancel)?;
    if let Some(next) = &mut page.next
        && final_position.is_none_or(|position| next.position >= position)
    {
        next.position = cursor.min(at);
    }
    Ok(page)
}

/// One Fetched Row: an Object's Encoded Entry, or a Record Rebuilt From Its Columns.
enum Row {
    Object(Vec<u8>),
    Record(Result<StoredRecord>),
}

impl Row {
    fn size(&self) -> usize {
        match self {
            Self::Object(data) => data.len(),
            Self::Record(record) => record.as_ref().map_or(0, |record| record.payload.len()),
        }
    }
}

pub(super) fn ipc(batch: &RecordBatch) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut writer = StreamWriter::try_new(&mut data, &batch.schema()).map_err(|_| invalid("Arrow IPC schema encoding failed"))?;
    writer.write(batch).map_err(|_| invalid("Arrow IPC encoding failed"))?;
    writer.finish().map_err(|_| invalid("Arrow IPC finish failed"))?;
    drop(writer);
    Ok(data)
}

pub(super) fn from_ipc(data: &[u8]) -> Result<RecordBatch> {
    let mut reader = StreamReader::try_new(Cursor::new(data), None).map_err(|_| incompatible())?;
    let batch = reader.next().transpose().map_err(|_| incompatible())?.ok_or_else(incompatible)?;
    if reader.next().is_some() {
        return Err(incompatible());
    }
    Ok(batch)
}

/* === Private Functions === */

/// The Least String Above Every String Starting With `prefix`; None When Every String From `prefix` Up Starts With It.
fn successor(prefix: &str) -> Option<String> {
    let mut chars = prefix.chars().collect::<Vec<_>>();
    while let Some(last) = chars.pop() {
        if let Some(next) = (last as u32 + 1..=char::MAX as u32).find_map(char::from_u32) {
            chars.push(next);
            return Some(chars.into_iter().collect());
        }
    }
    None
}

/// The Positions of a Nested Sample Chunk.
pub(super) fn sample_positions(batch: &RecordBatch) -> Result<&UInt64Array> {
    batch
        .column_by_name("_storage")
        .and_then(|array| array.as_any().downcast_ref::<arrow_array::StructArray>())
        .and_then(|storage| storage.column_by_name("position"))
        .and_then(|array| array.as_any().downcast_ref::<UInt64Array>())
        .ok_or_else(|| invalid("native source has no positions"))
}

fn positions(batch: &RecordBatch) -> Result<&UInt64Array> {
    batch
        .column_by_name("_storage.position")
        .and_then(|array| array.as_any().downcast_ref::<UInt64Array>())
        .ok_or_else(|| invalid("native source has no positions"))
}

/* === Tests === */
