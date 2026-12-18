/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Commit Atomic Storage Mutations

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeMap, BTreeSet},
    result, slice,
};

// Third Party Imports
use harmos_query::{
    columnar::{ColumnKind, ColumnSource},
    source,
};
use harmos_storage::{
    CompoundOutcome, CompoundReceipt, CompoundWrite, Identifier, MutationHeader, MutationReceipt, MutationValue, ObjectEntry, ObjectKey,
    ObjectVersionToken, Result, StorageCursor,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

// Local Imports
use super::{
    State, columns, conflict, db, decode, encode, files, integer, invalid, meta, rows, save_mutation_receipt, set_meta, text, unsigned,
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(super) fn commit(
    state: &mut State, position: &StorageCursor, items: &[CompoundWrite], header: &MutationHeader,
) -> Result<MutationReceipt> {
    state.check()?;
    state.history.check(&position.history)?;
    let tx = state.connection.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
    let prior: Option<Vec<u8>> = tx
        .query_row("SELECT data FROM storage_mutations WHERE id=?1", [text(&header.mutation)?], |row| row.get(0))
        .optional()
        .map_err(db)?;
    if let Some(prior) = prior {
        return decode(&prior);
    }
    let first = match &items[0] {
        CompoundWrite::Object { schema, .. } => schema.position.sequence,
        item => item.position().sequence,
    };
    if first <= meta(&tx, "saved")? {
        return Err(conflict("Commit Mutation: Refresh Its Source Position"));
    }

    // Roll Back Every Effect on a Late Conflict, Keeping the Refusal Receipt.
    tx.execute_batch("SAVEPOINT compound_effects").map_err(db)?;
    let mut outcome = CompoundOutcome::Applied {
        positions: items.iter().map(|item| item.position().clone()).collect(),
    };
    for (index, item) in items.iter().enumerate() {
        match item {
            CompoundWrite::Object { expected, schema, value } => {
                state.catalog.validate_value(&value.value, state.settings.chunk_bytes)?;
                let current = current(&tx, &value.value.schema.id, &value.value.item)?;
                if current.as_ref() != expected.as_ref() {
                    outcome = CompoundOutcome::Conflict { index, current };
                    break;
                }
                rows::put_schema(&tx, &state.history, schema)?;
                rows::insert(
                    &tx,
                    &state.history,
                    rows::WriteRow {
                        position: &value.position,
                        kind: 1,
                        schema: Some(&value.value.schema),
                        item: Some(value.value.item.as_str()),
                        scope: value.value.scope.as_ref().map(Identifier::as_str),
                        stream: None,
                        time: None,
                        data: encode(value)?,
                    },
                )?;
                let batch = source::objects(schema, slice::from_ref(value))?;
                let source = ColumnSource {
                    kind: ColumnKind::Objects,
                    schema: schema.key.clone(),
                };
                columns::index(&tx, &source, &batch)?;
            }
            CompoundWrite::Delete { position, schema, item, expected } => {
                let current = current(&tx, schema, item)?;
                if expected.is_some() && current.as_ref() != expected.as_ref() {
                    outcome = CompoundOutcome::Conflict { index, current };
                    break;
                }
                tx.execute(
                    "INSERT INTO storage_object_deletions VALUES(?1,?2,?3)",
                    params![integer(position.sequence)?, schema.as_str(), item.as_str()],
                )
                .map_err(db)?;
            }
            CompoundWrite::Record(record) => {
                rows::insert(&tx, &state.history, rows::WriteRow::record(record))?;
                let schema = rows::schema(&tx, &record.schema, record.position.sequence)?;
                let batch = source::records(&schema, std::iter::once(record))?;
                let source = ColumnSource {
                    kind: ColumnKind::Records,
                    schema: record.schema.clone(),
                };
                columns::index(&tx, &source, &batch)?;
            }
            CompoundWrite::Scope { position, scope } => delete_scope(&tx, position, scope)?,
        }
    }
    if matches!(outcome, CompoundOutcome::Conflict { .. }) {
        tx.execute_batch("ROLLBACK TO compound_effects").map_err(db)?;
    }
    tx.execute_batch("RELEASE compound_effects").map_err(db)?;
    let receipt = header.complete(MutationValue::Compound(CompoundReceipt { position: position.clone(), outcome }));
    save_mutation_receipt(&tx, &receipt)?;
    rows::save(&tx, position.sequence)?;
    tx.execute("INSERT INTO storage_compound_ranges VALUES(?1,?2)", params![integer(first)?, integer(position.sequence)?]).map_err(db)?;
    tx.commit().map_err(db)?;
    if items.iter().any(|item| matches!(item, CompoundWrite::Scope { .. })) {
        reclaim(state)?;
    }
    Ok(receipt)
}

pub(super) fn current(connection: &Connection, schema: &Identifier, item: &ObjectKey) -> Result<Option<ObjectVersionToken>> {
    let data: Option<Vec<u8>> = connection
        .query_row(
            "SELECT data FROM storage_rows r WHERE kind=1 AND schema_id=?1 AND item=?2
         AND NOT EXISTS(SELECT 1 FROM storage_object_deletions d WHERE d.schema_id=r.schema_id AND d.item=r.item AND d.position>r.position)
         AND NOT EXISTS(SELECT 1 FROM storage_row_deletions d WHERE d.position=r.position)
         ORDER BY position DESC LIMIT 1",
            params![schema.as_str(), item.as_str()],
            |row| row.get(0),
        )
        .optional()
        .map_err(db)?;
    data.as_deref().map(decode::<ObjectEntry>).transpose().map(|entry| entry.map(|entry| entry.version))
}

/// The Positions a Cut Can See: Single Object or Record Rows, or a Stream's Sample Ranges Kept as Ranges Rather Than Expanded
/// Row by Row.
pub(super) enum Visible {
    Rows(BTreeSet<u64>),
    /// Inclusive, Disjoint and in Ascending Order of Their First Position.
    Ranges(Vec<(u64, u64)>),
}

impl Visible {
    pub(super) fn contains(&self, position: &u64) -> bool {
        match self {
            Self::Rows(rows) => rows.contains(position),
            Self::Ranges(ranges) => {
                let after = ranges.partition_point(|(start, _)| start <= position);
                after > 0 && *position <= ranges[after - 1].1
            }
        }
    }
}

pub(super) fn visible_positions(connection: &Connection, source: &ColumnSource, first: u64, last: u64, at: u64) -> Result<Visible> {
    let kind = match source.kind {
        ColumnKind::Objects => 1,
        ColumnKind::Records => 2,
        ColumnKind::Stream => return visible_ranges(connection, source, first, last, at),
    };
    let mut query = connection
        .prepare(
            "SELECT position FROM storage_rows r WHERE position>=?1 AND position<=?2 AND kind=?4 AND schema_key=?5
         AND NOT EXISTS(SELECT 1 FROM storage_row_deletions d WHERE d.position=r.position AND d.deleted_at<=?3)
         AND NOT EXISTS(SELECT 1 FROM storage_object_deletions d WHERE r.kind=1 AND d.schema_id=r.schema_id AND d.item=r.item
                        AND d.position>r.position AND d.position<=?3)",
        )
        .map_err(db)?;
    let rows = query
        .query_map(params![integer(first)?, integer(last)?, integer(at)?, kind, text(&source.schema)?], |row| unsigned(row, 0))
        .map_err(db)?
        .collect::<result::Result<BTreeSet<_>, _>>()
        .map_err(db)?;
    Ok(Visible::Rows(rows))
}

pub(super) fn reclaim(state: &mut State) -> Result<()> {
    release(state)?;
    // Deleted Executions Leave Free Pages; Return Them to the Disk Once They Pass a Quarter of the Database, So Pages
    // That Ordinary Writes Free and Reuse Stay Put.
    let (free, pages): (i64, i64) = state
        .connection
        .query_row("SELECT freelist_count,page_count FROM pragma_freelist_count(),pragma_page_count()", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .map_err(db)?;
    if free.saturating_mul(4) > pages {
        state.connection.execute_batch("PRAGMA incremental_vacuum").map_err(db)?;
    }
    Ok(())
}

/// Delete What No Retained Cut Still Sees.
fn release(state: &mut State) -> Result<()> {
    let floor = meta(&state.connection, "floor")?;
    if floor == 0 {
        return files::reclaim(state);
    }
    let oldest = state
        .connection
        .query_row("SELECT coalesce(min(position),9223372036854775807) FROM storage_retained_cuts WHERE scope IS NULL", [], |row| {
            unsigned(row, 0)
        })
        .map_err(db)?;
    // Every Snapshot Close Reclaims, So Each Lookup Starts From the Small Pending-Deletion Tables and Never Scans Rows or Sample Ranges.
    let tx = state.connection.transaction().map_err(db)?;
    tx.execute_batch("CREATE TEMP TABLE reclaim_rows(position INTEGER PRIMARY KEY);
        INSERT INTO reclaim_rows SELECT r.position FROM storage_row_deletions d CROSS JOIN storage_rows r ON r.position=d.position
        WHERE NOT EXISTS(SELECT 1 FROM storage_retained_cuts c WHERE c.position>=r.position AND c.position<d.deleted_at AND (c.scope IS NULL OR c.scope=r.scope));").map_err(db)?;
    // A Deletion Marker Outlives Its Row Only Until Reclaim, So Each Close Visits Pending Deletions Alone.
    tx.execute_batch(
        "DELETE FROM storage_index_entries WHERE position IN(SELECT position FROM reclaim_rows);
        DELETE FROM storage_rows WHERE position IN(SELECT position FROM reclaim_rows);
        DELETE FROM storage_row_deletions WHERE position IN(SELECT position FROM reclaim_rows);
        DROP TABLE reclaim_rows;",
    )
    .map_err(db)?;
    // Only the Ranges Freed Now Can Leave a Chunk Unreferenced, So Reads Releasing Snapshots Never Sweep Every Chunk.
    let mut freed: Vec<(String, u64, u64)> = Vec::new();
    {
        let mut query = tx
            .prepare(
                "DELETE FROM storage_sample_ranges WHERE first IN(SELECT r.first FROM storage_scope_deletions d
                CROSS JOIN storage_sample_streams s ON s.scope=d.scope CROSS JOIN storage_sample_ranges r ON r.stream=s.id AND r.first<d.position AND r.last<d.position
                WHERE NOT EXISTS(SELECT 1 FROM storage_retained_cuts c
                WHERE c.position>=r.first AND c.position<d.position AND (c.scope IS NULL OR c.scope=s.scope)))
                RETURNING stream,first,last",
            )
            .map_err(db)?;
        let ranges = query
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, unsigned(row, 1)?, unsigned(row, 2)?)))
            .map_err(db)?
            .collect::<result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let mut schema = tx.prepare_cached("SELECT schema_key FROM storage_sample_streams WHERE id=?1").map_err(db)?;
        for (stream, first, last) in ranges {
            freed.push((schema.query_row([stream], |row| row.get(0)).map_err(db)?, first, last));
        }
    }
    // Index Entries Carry No Range, So One Pass Drops Every Entry Inside a Freed Range, However Finely Streams Interleave.
    if !freed.is_empty() {
        tx.execute_batch("CREATE TEMP TABLE reclaim_ranges(first INTEGER PRIMARY KEY,last INTEGER NOT NULL)").map_err(db)?;
        let mut insert = tx.prepare("INSERT INTO reclaim_ranges VALUES(?1,?2)").map_err(db)?;
        for (_, first, last) in &freed {
            insert.execute(params![integer(*first)?, integer(*last)?]).map_err(db)?;
        }
        drop(insert);
        tx.execute_batch(
            "DELETE FROM storage_index_entries WHERE EXISTS(SELECT 1 FROM reclaim_ranges r
            WHERE r.first=(SELECT max(first) FROM reclaim_ranges WHERE first<=storage_index_entries.position) AND storage_index_entries.position<=r.last);
            DROP TABLE reclaim_ranges;",
        )
        .map_err(db)?;
    }
    // Only Streams Keep Arrow Chunks; One Is Reclaimed Once No Visible Sample Range Covers It.
    let mut candidates = BTreeMap::new();
    for (schema, first, last) in &freed {
        let mut query = tx
            .prepare_cached("SELECT c.id,c.source,c.first,c.last,f.scope FROM arrow_chunks c JOIN storage_stream_files f ON f.id=c.file WHERE c.last>=?1 AND c.first<=?2")
            .map_err(db)?;
        let rows = query
            .query_map(params![integer(*first)?, integer(*last)?], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    (unsigned(row, 2)?, unsigned(row, 3)?, row.get::<_, Option<String>>(4)?),
                ))
            })
            .map_err(db)?
            .collect::<result::Result<Vec<_>, _>>()
            .map_err(db)?;
        for (id, source, span) in rows {
            let source: ColumnSource = decode(source.as_bytes())?;
            if &text(&source.schema)? == schema {
                candidates.insert(id, (source, span));
            }
        }
    }
    let mut reclaimed = false;
    // A Chunk Holds One Scope's Rows, While Other Scopes' Chunks Can Span the Same Positions, So Only Its Scope's
    // Visible Ranges Keep It.
    for (id, (source, (first, last, scope))) in candidates {
        let referenced: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM storage_sample_ranges r JOIN storage_sample_streams s ON s.id=r.stream WHERE s.schema_key=?1
                AND s.scope IS ?4 AND r.first>=coalesce((SELECT max(o.first) FROM storage_sample_ranges o WHERE o.stream=r.stream AND o.first<=?2),0) AND r.first<=?3 AND r.last>=?2)",
                params![text(&source.schema)?, integer(first)?, integer(last)?, scope],
                |row| row.get(0),
            )
            .map_err(db)?;
        if !referenced {
            tx.execute("DELETE FROM arrow_chunks WHERE id=?1", [id]).map_err(db)?;
            reclaimed = true;
        }
    }
    // A Stream File Without Chunks Holds Only Reclaimed Bytes; It Is Deleted Once Its Catalog Row Is Gone.
    let emptied = if reclaimed {
        let mut query = tx
            .prepare("SELECT id FROM storage_stream_files f WHERE NOT EXISTS(SELECT 1 FROM arrow_chunks c WHERE c.file=f.id)")
            .map_err(db)?;
        query.query_map([], |row| row.get::<_, i64>(0)).map_err(db)?.collect::<result::Result<Vec<_>, _>>().map_err(db)?
    } else {
        Vec::new()
    };
    for file in &emptied {
        tx.execute("DELETE FROM stream_previews WHERE file=?1", [file]).map_err(db)?;
        tx.execute("DELETE FROM storage_stream_files WHERE id=?1", [file]).map_err(db)?;
    }
    let prune = floor > state.pruned && oldest >= floor;
    if prune {
        for table in ["projection_pages", "projection_changes", "projection_cuts", "projection_bucket_outputs", "projection_bucket_cuts"] {
            tx.execute(&format!("DELETE FROM {table} WHERE frontier<?1"), [integer(floor)?]).map_err(db)?;
        }
        let stale: bool = tx
            .query_row("SELECT EXISTS(SELECT 1 FROM projection_bucket_state WHERE frontier<?1)", [integer(floor)?], |row| row.get(0))
            .map_err(db)?;
        if stale {
            tx.execute("DELETE FROM projection_bucket_members WHERE (name,revision) IN(SELECT name,revision FROM projection_bucket_state WHERE frontier<?1)", [integer(floor)?]).map_err(db)?;
            tx.execute("DELETE FROM projection_bucket_state WHERE frontier<?1", [integer(floor)?]).map_err(db)?;
        }
    }
    tx.commit().map_err(db)?;
    if prune {
        state.pruned = floor;
    }
    state.streams.remove(&emptied)?;
    files::reclaim(state)
}

/* === Private Functions === */

/// A Stream's Sample Ranges a Cut Can See Within `first..=last`, Merged So Only the Range Starting Nearest Below a Position Can Hold It.
fn visible_ranges(connection: &Connection, source: &ColumnSource, first: u64, last: u64, at: u64) -> Result<Visible> {
    let mut query = connection
        .prepare(
            "SELECT r.first,r.last FROM storage_sample_ranges r JOIN storage_sample_streams s ON s.id=r.stream WHERE s.schema_key=?1
        AND r.first>=coalesce((SELECT max(first) FROM storage_sample_ranges WHERE first<=?2),0) AND r.first<=?3 AND r.last>=?2
        AND NOT EXISTS(SELECT 1 FROM storage_scope_deletions d WHERE d.scope=s.scope AND d.position>r.last AND d.position<=?4)",
        )
        .map_err(db)?;
    let mut ranges = query
        .query_map(params![text(&source.schema)?, integer(first)?, integer(last)?, integer(at)?], |row| {
            Ok((unsigned(row, 0)?.max(first), unsigned(row, 1)?.min(last).min(at)))
        })
        .map_err(db)?
        .collect::<result::Result<Vec<_>, _>>()
        .map_err(db)?;
    ranges.retain(|(start, end)| start <= end);
    ranges.sort_unstable();
    ranges.dedup_by(|next, kept| {
        let overlaps = next.0 <= kept.1.saturating_add(1);
        kept.1 = if overlaps { kept.1.max(next.1) } else { kept.1 };
        overlaps
    });
    Ok(Visible::Ranges(ranges))
}

fn delete_scope(connection: &Connection, position: &StorageCursor, scope: &Identifier) -> Result<()> {
    let active: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM storage_files f LEFT JOIN storage_file_sessions s USING(id)
         WHERE f.scope=?1 AND f.finished IS NULL AND coalesce(s.abandoned,0)=0)",
            [scope.as_str()],
            |row| row.get(0),
        )
        .map_err(db)?;
    if active {
        return Err(invalid("Delete Scope: Finish or Abandon Its Active File Productions"));
    }

    // Delete All Revisions of Objects Whose Current Identity Belongs to This Scope.
    connection
        .execute(
            "INSERT OR IGNORE INTO storage_row_deletions
         SELECT position,?2 FROM storage_rows WHERE scope=?1 OR (kind=1 AND (schema_id,item) IN
           (SELECT schema_id,item FROM storage_rows r WHERE kind=1 AND scope=?1
            AND position=(SELECT max(o.position) FROM storage_rows o WHERE o.kind=1 AND o.schema_id=r.schema_id AND o.item=r.item)))",
            params![scope.as_str(), integer(position.sequence)?],
        )
        .map_err(db)?;
    let generation =
        meta(connection, "deletion_generation")?.checked_add(1).ok_or_else(|| invalid("Delete Scope: Generation Exhausted"))?;
    connection
        .execute(
            "INSERT OR IGNORE INTO deleted_files SELECT id,?2 FROM storage_files WHERE scope=?1",
            params![scope.as_str(), integer(generation)?],
        )
        .map_err(db)?;
    connection.execute("DELETE FROM storage_retained_snapshots WHERE owner=?1", [scope.as_str()]).map_err(db)?;
    connection
        .execute("INSERT INTO storage_scope_deletions VALUES(?1,?2)", params![scope.as_str(), integer(position.sequence)?])
        .map_err(db)?;
    set_meta(connection, "deletion_generation", generation)?;
    set_meta(connection, "floor", position.sequence)?;
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {

    use harmos_storage::{FileMetadata, StorageBackend, StoreHistory, execution::Execution};

    use super::*;
    use crate::backend::{Backend, BackendSettings, standalone_gate};
    use crate::persisted::Scope;

    #[tokio::test]
    async fn scope_deletion_requires_settled_productions_without_touching_other_scopes() {
        // Open the Native Backend and Create an Unfinished Scoped Production.
        let history = StoreHistory {
            store: Identifier::new("store").unwrap(),
            epoch: Identifier::new("epoch").unwrap(),
        };
        let directory = tempfile::tempdir().unwrap();
        let backend = Backend::new(
            directory.path().join("storage.sqlite3"),
            history.clone(),
            BackendSettings::small(),
            Execution::default(),
            standalone_gate(&directory.path().join("storage.sqlite3")),
        )
        .unwrap();
        backend.create_session().await.unwrap();
        let scope = Scope::CycleSeal("cycle").identifier().unwrap();
        let metadata = FileMetadata {
            id: Identifier::new("upload").unwrap(),
            scope: Some(scope.clone()),
            media_type: "application/octet-stream".into(),
            expected_length: None,
            expected_sha256: None,
        };
        let file = backend.create_file_production(&metadata).await.unwrap();
        let other = backend
            .create_file_production(&FileMetadata {
                id: Identifier::new("other-upload").unwrap(),
                scope: Some(Scope::CycleSeal("cycle/other").identifier().unwrap()),
                ..metadata
            })
            .await
            .unwrap();
        let at = StorageCursor { history, sequence: 1 };

        // Refuse the Exact Scope Before Writing Any Deletion State.
        {
            let state = backend.state.lock().await;
            assert!(matches!(delete_scope(&state.connection, &at, &scope), Err(harmos_storage::Error::InvalidInput { .. })));
            let deleted: i64 = state.connection.query_row("SELECT count(*) FROM deleted_files", [], |row| row.get(0)).unwrap();
            assert_eq!(deleted, 0);
        }

        // Settlement Unblocks Deletion Without Settling a Prefix-Related Scope.
        backend.delete_file_production(&file).await.unwrap();
        {
            let state = backend.state.lock().await;
            delete_scope(&state.connection, &at, &scope).unwrap();
            let deleted: String = state.connection.query_row("SELECT id FROM deleted_files", [], |row| row.get(0)).unwrap();
            assert_eq!(deleted, file.id.as_str());
        }
        assert_eq!(backend.get_file_production(&other).await.unwrap().phase, harmos_storage::FilePhase::Producing);
        backend.delete_session().await.unwrap();
    }
}
