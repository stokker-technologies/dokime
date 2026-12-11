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
use arrow_array::{Array, Float64Array, Int64Array, RecordBatch, StringArray, TimestampNanosecondArray, UInt64Array};
use arrow_ipc::{reader::StreamReader, writer::StreamWriter};
use harmos_query::columnar::{self, ColumnKind, ColumnSource, ScanEvidence};
use rusqlite::{Connection, params};

// Local Imports
use super::*;
use crate::ipc::{BatchIndex, Projection};

/* === Constants === */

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
    AND (?5 IS NULL OR c.end_ns IS NULL OR c.end_ns>=?5) AND (?6 IS NULL OR c.start_ns IS NULL OR c.start_ns<?6) ORDER BY c.first LIMIT 2";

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
    pending.reverse();
    while let Some(range) = pending.pop() {
        let mut part = batch.slice(range.start, range.len());
        if part.get_array_memory_size() > settings.chunk_bytes.get() {
            let indices = (0..part.num_rows()).map(|row| row as u64).collect::<Vec<_>>();
            part = columnar::take(&part, &indices)?;
        }
        if part.num_rows() > settings.chunk_rows.get() || part.get_array_memory_size() > settings.chunk_bytes.get() {
            if range.len() == 1 {
                return Err(exhausted());
            }
            let middle = range.start + range.len() / 2;
            pending.push(middle..range.end);
            pending.push(range.start..middle);
            continue;
        }
        store_chunk(connection, files, source, &part)?;
    }
    Ok(())
}

fn store_chunk(connection: &Connection, files: &mut super::streams::Files, source: &ColumnSource, batch: &RecordBatch) -> Result<()> {
    let flat = columnar::flatten(batch)?;
    let positions = positions(&flat)?;
    // The Catalog Keeps Each Distinct Arrow Schema Once; Chunk Bytes Go to the Stream's File in This Scope.
    let schema = ipc(&RecordBatch::new_empty(batch.schema()))?;
    connection.execute("INSERT OR IGNORE INTO arrow_schemas(data) VALUES(?1)", [&schema]).map_err(db)?;
    let schema: i64 = connection.query_row("SELECT id FROM arrow_schemas WHERE data=?1", [&schema], |row| row.get(0)).map_err(db)?;
    let scope = flat
        .column_by_name("_storage.scope")
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .and_then(|scopes| (!scopes.is_null(0)).then(|| scopes.value(0).to_owned()));
    let (file, block) = files.append(connection, &text(source)?, scope.as_deref(), batch.schema(), batch)?;
    let last = positions.value(batch.num_rows() - 1);
    // Sample Chunks Advance Their File's Previews Before They Join the Catalog.
    if source.schema.id.as_str().starts_with(crate::telemetry::layout::PREFIX) {
        files.advance_previews(connection, file, batch, last)?;
    }
    let times = flat
        .column_by_name("_storage.source_time")
        .and_then(|column| column.as_any().downcast_ref::<TimestampNanosecondArray>())
        .map_or((None, None), |times| (times.iter().flatten().min(), times.iter().flatten().max()));
    connection
        .execute(
            "INSERT INTO arrow_chunks(source,first,last,rows,schema,block,file,start_ns,end_ns) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                text(source)?,
                integer(positions.value(0))?,
                integer(last)?,
                batch.num_rows() as i64,
                schema,
                encode(&block)?,
                file,
                times.0,
                times.1
            ],
        )
        .map_err(db)?;
    let chunk = connection.last_insert_rowid();
    for (field, column) in flat.schema().fields().iter().zip(flat.columns()) {
        let range = column
            .as_any()
            .downcast_ref::<Float64Array>()
            .map(|column| {
                let finite = column.iter().flatten().filter(|value| value.is_finite()).collect::<Vec<_>>();
                (finite.iter().copied().reduce(f64::min), finite.iter().copied().reduce(f64::max))
            })
            .unwrap_or((None, None));
        let time = if let Some(array) = column.as_any().downcast_ref::<Int64Array>() {
            (array.iter().flatten().min(), array.iter().flatten().max())
        } else if let Some(array) = column.as_any().downcast_ref::<TimestampNanosecondArray>() {
            (array.iter().flatten().min(), array.iter().flatten().max())
        } else {
            (None, None)
        };
        connection
            .execute(
                "INSERT INTO arrow_columns VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![chunk, field.name(), column.get_array_memory_size() as i64, range.0, range.1, time.0, time.1],
            )
            .map_err(db)?;
    }
    super::index::maintain(connection, source, &flat)?;
    Ok(())
}

pub(super) fn read_chunk(state: &State, chunk: i64, metadata: &[&str], values: &[String], maximum: usize) -> Result<RecordBatch> {
    let (schema, block, file): (Vec<u8>, Vec<u8>, i64) = state
        .connection
        .query_row("SELECT s.data,c.block,c.file FROM arrow_chunks c JOIN arrow_schemas s ON s.id=c.schema WHERE c.id=?1", [chunk], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(db)?;
    let projection = Projection::new(from_ipc(&schema)?.schema(), metadata, values).map_err(product)?;
    super::streams::read(state.streams.root(), file, &decode::<BatchIndex>(&block)?, &projection, maximum)
}

/// Every Metadata Column a Sample Read Needs and Every Payload Field of One Stored Sample Chunk.
pub(super) fn read_samples(connection: &Connection, root: &std::path::Path, chunk: i64) -> Result<RecordBatch> {
    let (schema, block, file): (Vec<u8>, Vec<u8>, i64) = connection
        .query_row("SELECT s.data,c.block,c.file FROM arrow_chunks c JOIN arrow_schemas s ON s.id=c.schema WHERE c.id=?1", [chunk], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .map_err(db)?;
    let schema = from_ipc(&schema)?.schema();
    let values = match schema.field_with_name("payload").map(|field| field.data_type()) {
        Ok(arrow_schema::DataType::Struct(fields)) => fields.iter().map(|field| field.name().clone()).collect::<Vec<_>>(),
        _ => return Err(incompatible()),
    };
    let projection = Projection::new(schema, &crate::telemetry::layout::METADATA, &values).map_err(product)?;
    super::streams::read(root, file, &decode::<BatchIndex>(&block)?, &projection, usize::MAX)
}

fn product(source: crate::Error) -> Error {
    Error::backend("Process Arrow Chunk", BackendFailure::Corrupt, source)
}

pub(super) fn scan(state: &State, snapshot: &BackendSnapshot, read: &ArrowScan, cancel: &Cancellation, history: bool) -> Result<ArrowPage> {
    cancel.check()?;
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
    let chunks = state
        .connection
        .prepare_cached(CHUNKS)
        .map_err(db)?
        .query_map(params![source, integer(after)?, integer(snapshot.at.sequence)?, files, lower_ns, upper_ns], |row| {
            Ok((row.get::<_, i64>(0)?, unsigned(row, 1)?, unsigned(row, 2)?, size(row, 3)?))
        })
        .map_err(db)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(db)?;
    let Some(&(chunk, first, last, count)) = chunks.first() else {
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
    let complete = last >= snapshot.at.sequence || chunks.len() < 2;
    let mut pruned = false;
    if let Some(predicate) = &read.predicate {
        let (minimum, maximum): (Option<f64>, Option<f64>) = state
            .connection
            .query_row("SELECT minimum,maximum FROM arrow_columns WHERE chunk=?1 AND name=?2", params![chunk, predicate.column], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(db)?;
        pruned |= predicate.lower.zip(maximum).is_some_and(|(lower, maximum)| maximum < lower)
            || predicate.upper.zip(minimum).is_some_and(|(upper, minimum)| minimum >= upper);
    }
    if pruned {
        let mut page = columnar::finish_page(
            snapshot,
            read,
            &empty,
            ScanEvidence {
                complete,
                bytes: 0,
                columns: Vec::new(),
                payload_rows: 0,
            },
            cancel,
        )?;
        if let Some(next) = &mut page.next {
            next.position = last.min(snapshot.at.sequence);
        }
        return Ok(page);
    }
    if count > read.work.rows.get() {
        return Err(exhausted());
    }
    let bytes_read = required.iter().try_fold(0usize, |bytes, name| {
        let length: usize = state
            .connection
            .query_row("SELECT data FROM arrow_columns WHERE chunk=?1 AND name=?2", params![chunk, name], |row| size(row, 0))
            .map_err(db)?;
        Ok::<_, Error>(bytes.saturating_add(length))
    })?;
    if bytes_read.saturating_mul(4) > read.work.bytes.get() {
        return Err(exhausted());
    }
    let metadata = required.iter().filter_map(|name| name.strip_prefix("_storage.")).collect::<Vec<_>>();
    let payload = required
        .iter()
        .filter_map(|name| name.strip_prefix("payload.").map(|path| path.split('.').next().unwrap().to_owned()))
        .collect::<Vec<_>>();
    let projected = read_chunk(state, chunk, &metadata, &payload, read.work.bytes.get())?;
    let mut batch = columnar::flatten(&projected)?;
    let mut counters = state.work();
    counters.source_rows += count as u64;
    counters.source_bytes += bytes_read as u64;
    counters.decoded_chunks += 1;
    if bytes_read.saturating_add(batch.get_array_memory_size().saturating_mul(3)) > read.work.bytes.get() {
        return Err(exhausted());
    }
    let scopes = batch.column_by_name("_storage.scope").and_then(|column| column.as_any().downcast_ref::<StringArray>());
    let mut indices = Vec::new();
    let visible = compound::visible_positions(&state.connection, &read.source, first, last, snapshot.at.sequence)?;
    for (index, position) in positions(&batch)?.values().iter().enumerate() {
        if visible.contains(position)
            && scope.as_ref().is_none_or(|scope| scopes.is_some_and(|scopes| !scopes.is_null(index) && scopes.value(index) == scope))
        {
            indices.push(index as u64);
        }
    }
    batch = columnar::take(&batch, &indices)?;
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
        next.position = last.min(snapshot.at.sequence);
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
    let mut query = state
        .connection
        .prepare_cached(
            "SELECT position,scope,item,stream,time_ns,data FROM storage_rows WHERE kind=?1 AND schema_key=?2 AND position>?3 AND position<=?4
             AND (?5 IS NULL OR scope=?5) AND (?6 IS NULL OR item>=?6) AND (?7 IS NULL OR item<?7) ORDER BY position LIMIT ?8",
        )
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
        let mut visible = super::compound::visible_positions(&state.connection, &read.source, first, last, at)?;
        if objects && !history {
            // Only Each Object's Revision Current at the Cut Is Visible.
            let latest = current
                .query_map(params![key, integer(at)?, integer(first)?, integer(last)?], |row| unsigned(row, 0))
                .map_err(db)?
                .collect::<result::Result<BTreeSet<_>, _>>()
                .map_err(db)?;
            visible.retain(|position| latest.contains(position));
        }
        rows.extend(page.into_iter().filter(|(position, _)| visible.contains(position)));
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

fn positions(batch: &RecordBatch) -> Result<&UInt64Array> {
    batch
        .column_by_name("_storage.position")
        .and_then(|array| array.as_any().downcast_ref::<UInt64Array>())
        .ok_or_else(|| invalid("native source has no positions"))
}

/* === Tests === */
