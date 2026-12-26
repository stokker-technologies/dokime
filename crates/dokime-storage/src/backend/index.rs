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
use std::{mem, num::NonZeroUsize};

// Third Party Imports
use arrow_array::{Array, RecordBatch, StringArray};
use rusqlite::{Connection, OptionalExtension, params};

// Local Imports
use super::{State, columns, conflict, db, decode, encode, exhausted, incompatible, integer, invalid, text, unsigned};
use harmos_query::columnar::ArrowScan;
use harmos_query::columnar::Cancellation;
use harmos_query::columnar::ColumnKind;
use harmos_query::columnar::ColumnSource;
use harmos_query::index::IndexDefinition;
use harmos_query::index::IndexEntry;
use harmos_query::index::IndexPage;
use harmos_query::index::IndexRead;

use harmos_storage::DefinitionKind;
use harmos_storage::DefinitionOutcome;
use harmos_storage::Identifier;
use harmos_storage::MutationHeader;
use harmos_storage::{BackendSnapshot, Error, ReadLimits, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// An Index Entry With the Scope of Its Row.
type Entry = (IndexEntry, Option<String>);

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(super) fn definition(connection: &Connection, name: &Identifier) -> Result<(IndexDefinition, u64)> {
    let value = connection
        .query_row("SELECT definition,revision FROM storage_indexes WHERE name=?1", [name.as_str()], |row| {
            Ok((row.get::<_, Vec<u8>>(0)?, unsigned(row, 1)?))
        })
        .optional()
        .map_err(db)?;
    let Some((data, revision)) = value else {
        return Err(Error::IndexNotFound { name: name.clone() });
    };
    Ok((decode(&data)?, revision))
}

pub(super) fn register(
    state: &mut State, definition: &IndexDefinition, expected: Option<u64>, rebuild: bool, work: ReadLimits, cancel: &Cancellation,
    mutation: Option<&MutationHeader>,
) -> Result<DefinitionOutcome> {
    cancel.check()?;
    state.check()?;
    definition.validate()?;
    let mut tx = rusqlite::Transaction::new_unchecked(&state.connection, rusqlite::TransactionBehavior::Immediate).map_err(db)?;
    if let Some(outcome) = super::definition_mutations::replay(&tx, mutation, DefinitionKind::Index, &definition.name)? {
        return Ok(outcome);
    }
    let at = state.cursor()?;
    let snapshot = super::snapshots::create(state, &at)?;
    let result = (|| -> Result<u64> {
        let edit = tx.savepoint().map_err(db)?;
        let prior = edit
            .query_row("SELECT definition,revision FROM storage_indexes WHERE name=?1", [definition.name.as_str()], |row| {
                Ok((row.get::<_, Vec<u8>>(0)?, unsigned(row, 1)?))
            })
            .optional()
            .map_err(db)?;
        if prior.as_ref().map(|(_, revision)| *revision) != expected {
            return Err(conflict("Set Index Definition: Get Its Current Revision and Retry"));
        }
        let mut revision = 1;
        if let Some((data, current)) = prior {
            if decode::<IndexDefinition>(&data)? == *definition {
                return Ok(current);
            }
            if !rebuild {
                return Err(conflict("Set Index Definition: Request an Explicit Rebuild for a Changed Definition"));
            }
            revision =
                current.checked_add(1).ok_or_else(|| invalid("Set Index Definition: Create a New Index Name After Revision Exhaustion"))?;
        }
        edit.execute("INSERT INTO storage_indexes VALUES(?1,?2,?3,?4) ON CONFLICT(name) DO UPDATE SET revision=excluded.revision,source=excluded.source,definition=excluded.definition",params![definition.name.as_str(),integer(revision)?,text(&definition.source)?,encode(definition)?]).map_err(db)?;
        edit.execute("DELETE FROM storage_index_entries WHERE name=?1", [definition.name.as_str()]).map_err(db)?;
        let result = (|| {
            let mut read = ArrowScan {
                source: definition.source.clone(),
                columns: definition.columns.clone(),
                scope: None,
                predicate: None,
                time: None,
                start: 0,
                after: None,
                limits: work,
                work,
            };
            for column in ["_storage.position", "_storage.scope"] {
                if !read.columns.iter().any(|name| name == column) {
                    read.columns.push(column.into());
                }
            }
            let mut rows = 0usize;
            let mut bytes = 0usize;
            let mut key_bytes = 0usize;
            let mut entries = Vec::<Entry>::new();
            loop {
                cancel.check()?;
                let retained = entries.capacity().saturating_mul(mem::size_of::<Entry>()).saturating_add(key_bytes);
                if rows >= work.rows.get() || bytes.saturating_add(retained) >= work.bytes.get() {
                    return Err(exhausted());
                }
                read.work = ReadLimits {
                    rows: NonZeroUsize::new(work.rows.get() - rows).unwrap(),
                    bytes: NonZeroUsize::new(work.bytes.get() - bytes - retained).unwrap(),
                };
                read.limits = read.work;
                let page = columns::scan(state, &snapshot, &read, cancel, true)?;
                rows += page.scanned;
                bytes = bytes.saturating_add(page.bytes_read);
                let capacity = entries.len().saturating_add(page.batch.num_rows());
                if bytes.saturating_add(key_bytes).saturating_add(capacity.saturating_mul(mem::size_of::<Entry>())) > work.bytes.get() {
                    return Err(exhausted());
                }
                if capacity > entries.capacity() {
                    let available = work.bytes.get().saturating_sub(bytes).saturating_sub(key_bytes) / mem::size_of::<Entry>();
                    let target = capacity.max(entries.capacity().saturating_mul(2)).min(available);
                    entries.try_reserve_exact(target - entries.len()).map_err(|_| exhausted())?;
                }
                for row in 0..page.batch.num_rows() {
                    if row % 256 == 0 {
                        cancel.check()?;
                    }
                    let entry = (harmos_query::index::entry(&page.batch, definition, row)?, scope(&page.batch, row)?);
                    key_bytes =
                        key_bytes.saturating_add(entry.0.key.capacity()).saturating_add(entry.1.as_ref().map_or(0, String::capacity));
                    if bytes.saturating_add(key_bytes).saturating_add(entries.capacity().saturating_mul(mem::size_of::<Entry>()))
                        > work.bytes.get()
                    {
                        return Err(exhausted());
                    }
                    entries.push(entry);
                }
                if page.complete {
                    break;
                }
                read.after = page.next;
            }
            Ok(entries)
        })();
        let mut entries = result?;
        cancel.check()?;
        entries.sort_unstable();
        cancel.check()?;
        let mut insert = edit.prepare("INSERT INTO storage_index_entries VALUES(?1,?2,?3,?4,?5)").map_err(db)?;
        for (ordinal, (entry, scope)) in entries.iter().enumerate() {
            if ordinal % 256 == 0 {
                cancel.check()?;
            }
            insert
                .execute(params![definition.name.as_str(), integer(revision)?, &entry.key, integer(entry.position)?, scope])
                .map_err(db)?;
        }
        drop(insert);
        cancel.check()?;
        edit.commit().map_err(db)?;
        let mut counters = state.work();
        counters.index_prepares += 1;
        counters.index_entries += entries.len() as u64;
        Ok(revision)
    })();
    state.connection.execute("DELETE FROM storage_snapshot_leases WHERE token=?1", [&snapshot.token]).map_err(db)?;
    state.shared.leases.lock().map_err(|_| invalid("Register Index: Restart After the Lease Registry Failed"))?.remove(&snapshot.token);
    let outcome = DefinitionOutcome::capture(result)?;
    super::definition_mutations::write(&tx, mutation, DefinitionKind::Index, &definition.name, &outcome)?;
    tx.commit().map_err(db)?;
    Ok(outcome)
}

pub(super) fn maintain(connection: &Connection, source: &ColumnSource, batch: &RecordBatch) -> Result<()> {
    let mut query = connection.prepare("SELECT definition,revision FROM storage_indexes WHERE source=?1 ORDER BY name").map_err(db)?;
    let mut definitions = query.query([text(source)?]).map_err(db)?;
    while let Some(row) = definitions.next().map_err(db)? {
        let definition: IndexDefinition = decode(&row.get::<_, Vec<u8>>(0).map_err(db)?)?;
        let revision = unsigned(row, 1).map_err(db)?;
        let mut insert = connection.prepare("INSERT INTO storage_index_entries VALUES(?1,?2,?3,?4,?5)").map_err(db)?;
        for row in 0..batch.num_rows() {
            let entry = harmos_query::index::entry(batch, &definition, row)?;
            insert
                .execute(params![definition.name.as_str(), integer(revision)?, entry.key, integer(entry.position)?, scope(batch, row)?])
                .map_err(db)?;
        }
    }
    Ok(())
}

/// The Scope of a Flattened Row, Which Stream Index Entries Keep to Hide Samples of a Deleted Scope.
fn scope(batch: &RecordBatch, row: usize) -> Result<Option<String>> {
    let Some(column) = batch.column_by_name("_storage.scope") else {
        return Ok(None);
    };
    let scopes = column.as_any().downcast_ref::<StringArray>().ok_or_else(incompatible)?;
    Ok((!scopes.is_null(row)).then(|| scopes.value(row).to_owned()))
}

pub(super) fn scan(state: &State, snapshot: &BackendSnapshot, read: &IndexRead, cancel: &Cancellation) -> Result<IndexPage> {
    cancel.check()?;
    state.snapshot(snapshot)?;
    let tx = state.connection.unchecked_transaction().map_err(db)?;
    let (definition, revision) = definition(&tx, &read.name)?;
    read.validate(snapshot, &definition, revision)?;
    let direction = if read.descending { "DESC" } else { "ASC" };
    let base = read.lower.as_deref().unwrap_or_default().max(read.prefix.as_slice());
    let mut lower = (base, 0u64);
    let mut exclusive = false;
    if !read.descending
        && let Some(after) = &read.after
        && (after.key.as_slice(), after.position) >= lower
    {
        lower = (after.key.as_slice(), after.position);
        exclusive = true;
    }
    let end = prefix_end(&read.prefix);
    let mut upper = read.upper.as_deref().into_iter().chain(end.as_deref()).map(|key| (key, 0u64)).min();
    if read.descending
        && let Some(after) = &read.after
    {
        let seek = (after.key.as_slice(), after.position);
        upper = Some(upper.map_or(seek, |bound| bound.min(seek)));
    }
    let lower_comparison = if exclusive { ">" } else { ">=" };
    let upper_bound = if upper.is_some() { "AND (i.key,i.position)<(?6,?7)" } else { "AND ?6 IS NULL AND ?7 IS NULL" };
    let (join, scope, visible) = if definition.source.kind == ColumnKind::Stream {
        (
            // A Sample Entry Carries Its Scope, and Every Entry of the Index Belongs to Its One Source.
            "",
            "i.scope",
            "AND ?9 IS NOT NULL AND NOT EXISTS(SELECT 1 FROM storage_scope_deletions d WHERE d.scope=i.scope AND d.position>i.position AND d.position<=?3)",
        )
    } else {
        (
            "JOIN storage_rows s ON s.position=i.position AND s.schema_key=?9",
            "s.scope",
            "AND NOT EXISTS(SELECT 1 FROM storage_row_deletions d WHERE d.position=i.position AND d.deleted_at<=?3) AND NOT EXISTS(SELECT 1 FROM storage_object_deletions d JOIN storage_rows r ON r.schema_id=d.schema_id AND r.item=d.item WHERE r.kind=1 AND r.position=i.position AND d.position>r.position AND d.position<=?3)",
        )
    };
    let latest = if definition.source.kind == ColumnKind::Objects {
        "AND s.position=(SELECT max(o.position) FROM storage_rows o WHERE o.kind=1 AND o.schema_key=s.schema_key AND o.item=s.item AND o.position<=?3)"
    } else {
        ""
    };
    let sql = format!(
        "SELECT i.key,i.position FROM storage_index_entries i {join} WHERE i.name=?1 AND i.revision=?2 AND i.position<=?3 AND (?8 IS NULL OR {scope}=?8) {visible} AND (i.key,i.position){lower_comparison}(?4,?5) {upper_bound} {latest} ORDER BY i.key {direction},i.position {direction} LIMIT {}",
        read.limits.rows.get().saturating_add(1)
    );
    let mut query = tx.prepare(&sql).map_err(db)?;
    let mut rows = query
        .query(params![
            read.name.as_str(),
            integer(revision)?,
            integer(snapshot.at.sequence)?,
            lower.0,
            integer(lower.1)?,
            upper.map(|bound| bound.0),
            upper.map(|bound| integer(bound.1)).transpose()?,
            super::snapshots::read(state, snapshot)?.scope,
            text(&definition.source.schema)?,
        ])
        .map_err(db)?;
    let mut candidates = Vec::new();
    let mut bytes = 0usize;
    while let Some(row) = rows.next().map_err(db)? {
        cancel.check()?;
        let key = row.get_ref(0).map_err(db)?.as_blob().map_err(|_| incompatible())?;
        bytes = bytes.saturating_add(key.len() + mem::size_of::<Entry>());
        if candidates.len() == read.work.rows.get() || bytes > read.work.bytes.get() {
            return Err(exhausted());
        }
        candidates.push(IndexEntry {
            key: key.to_vec(),
            position: unsigned(row, 1).map_err(db)?,
        });
    }
    drop(rows);
    let mut counters = state.work();
    counters.index_entries += candidates.len() as u64;
    counters.index_steps += query.get_status(rusqlite::StatementStatus::VmStep) as u64;
    counters.index_prepares += 1;
    drop(counters);
    Ok(harmos_query::index::finish(snapshot, read, &definition, revision, candidates)?)
}

/* === Private Functions === */

fn prefix_end(prefix: &[u8]) -> Option<Vec<u8>> {
    let mut end = prefix.to_vec();
    while let Some(last) = end.pop() {
        if last != u8::MAX {
            end.push(last + 1);
            return Some(end);
        }
    }
    None
}

/* === Tests === */
