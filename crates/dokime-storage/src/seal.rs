/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Seal Digest

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::Path;

// Third Party Imports
use rayon::prelude::*;
use rusqlite::{Connection, OpenFlags, params, types::ValueRef};
use sha2::{Digest, Sha256};

// Local Imports
use crate::store::{Store, busy, off_worker};
use crate::{Error, Result, records};

/* === Constants === */

/// Each Leaf Covers 2^16 Positions, So Long Runs Split Into Many Leaves Hashed on Every Core.
const SPAN_BITS: u32 = 16;
/// A Tree Seal Leads With This Byte; a 32-Byte Seal Is a Sequential Digest Sealed Before Tree Seals.
const TREE: u8 = 2;

/* === Implementations === */

impl Store {
    /// Digest an Execution's Payload and Every Fact Through the Position It Closed At.
    ///
    /// Facts are split into fixed position spans hashed in parallel, each on its own read-only connection, then
    /// combined in span order; the digest depends on the evidence only, never on the core count. Nothing here holds
    /// the writer, so ingestion of other executions continues while a long run seals.
    pub(crate) fn seal_digest(&self, execution: &str, payload: &[u8]) -> Result<Vec<u8>> {
        let scope = records::scope(execution)?;
        let database = self.database.clone();
        let (through, first) = {
            let connection = reader(&database)?;
            let through: i64 = connection.query_row("SELECT through FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
            let first: Option<i64> = connection.query_row(
                "SELECT MIN(first) FROM (\
                 SELECT MIN(position) AS first FROM storage_rows INDEXED BY storage_scope_position WHERE kind=2 AND scope=?1 \
                 UNION ALL SELECT MIN(c.first) FROM arrow_chunks c JOIN storage_stream_files f ON f.id=c.file WHERE f.scope=?1)",
                [scope.as_str()],
                |row| row.get(0),
            )?;
            (through, first)
        };
        let mut hash = Sha256::new();
        hash.update([TREE]);
        hash.update((payload.len() as u64).to_le_bytes());
        hash.update(payload);
        hash.update(through.to_le_bytes());
        let Some(first) = first.filter(|first| *first <= through) else {
            return Ok(sealed(hash));
        };
        let spans = ((first as u64) >> SPAN_BITS..=(through as u64) >> SPAN_BITS).collect::<Vec<_>>();
        let leaves = off_worker(|| {
            spans
                .par_iter()
                .map_init(
                    || reader(&database),
                    |connection, span| {
                        let connection =
                            connection.as_ref().map_err(|error| Error::Invalid(format!("Seal Execution: Open a Reader: {error}")))?;
                        leaf(connection, scope.as_str(), through, *span)
                    },
                )
                .collect::<Result<Vec<_>>>()
        })?;
        for (span, leaf) in spans.iter().zip(leaves) {
            if let Some(leaf) = leaf {
                hash.update(span.to_le_bytes());
                hash.update(leaf);
            }
        }
        Ok(sealed(hash))
    }

    /// Whether an Execution's Evidence Still Matches the Seal It Was Saved With; Checked Once per Process.
    ///
    /// Callers pass the sealed row's payload and seal as read; hold no pooled reader while calling, since the
    /// digest opens its own.
    pub(crate) fn verify_seal(&self, execution: &str, payload: &[u8], seal: &[u8]) -> Result<bool> {
        let failed = || Error::Invalid("Verify Execution Seal: Restart After Seal Verification Failed".into());
        if self.verified.lock().map_err(|_| failed())?.get(execution).is_some_and(|verified| verified == seal) {
            return Ok(true);
        }
        let digest = match seal.first() {
            Some(&TREE) => self.seal_digest(execution, payload)?,
            _ => off_worker(|| sequential_digest(&reader(&self.database)?, execution))?,
        };
        if digest != seal {
            return Ok(false);
        }
        self.verified.lock().map_err(|_| failed())?.insert(execution.into(), seal.to_vec());
        Ok(true)
    }
}

/* === Private Functions === */

fn sealed(hash: Sha256) -> Vec<u8> {
    let mut seal = vec![TREE];
    seal.extend_from_slice(&hash.finalize());
    seal
}

/// The Single-Stream Digest Seals Carried Before Tree Seals; Kept So Their Evidence Still Verifies.
fn sequential_digest(connection: &Connection, execution: &str) -> Result<Vec<u8>> {
    let mut hash = Sha256::new();
    let payload: Vec<u8> = connection.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
    hash.update((payload.len() as u64).to_le_bytes());
    hash.update(payload);
    let through: i64 = connection.query_row("SELECT through FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
    // Each Fact's Position, Kind, Source Time and Stored Bytes, Through the Position Its Execution Closed At.
    let mut statement = connection.prepare(
        "SELECT position,item,time_ns,data FROM storage_rows INDEXED BY storage_scope_position WHERE kind=2 AND scope=?1 AND position<=?2 ORDER BY position",
    )?;
    let mut rows = statement.query(params![records::scope(execution)?.as_str(), through])?;
    while let Some(row) = rows.next()? {
        let (position, item, time, bytes) =
            (row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<i64>>(2)?, row.get::<_, Vec<u8>>(3)?);
        hash.update(position.to_le_bytes());
        hash.update((item.len() as u64).to_le_bytes());
        hash.update(item.as_bytes());
        hash.update(time.unwrap_or_default().to_le_bytes());
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    drop(rows);
    drop(statement);
    // Each Sample Chunk's Stream, Positions, Rows, Times and Verified Bytes, Through the Same Position.
    {
        let sql = "SELECT f.source,c.first,c.last,c.rows,c.start_ns,c.end_ns,c.offset,c.end,c.hash FROM arrow_chunks c JOIN storage_stream_files f ON f.id=c.file WHERE f.scope=?1 AND c.last<=?2 ORDER BY f.source,c.first";
        let mut query = connection.prepare(sql)?;
        let columns = query.column_count();
        let mut rows = query.query(params![records::scope(execution)?.as_str(), through])?;
        while let Some(row) = rows.next()? {
            for column in 0..columns {
                match row.get_ref(column)? {
                    ValueRef::Null => hash.update([0]),
                    ValueRef::Integer(value) => {
                        hash.update([1]);
                        hash.update(value.to_le_bytes());
                    }
                    ValueRef::Real(value) => {
                        hash.update([2]);
                        hash.update(value.to_le_bytes());
                    }
                    ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                        hash.update([3]);
                        hash.update((bytes.len() as u64).to_le_bytes());
                        hash.update(bytes);
                    }
                }
            }
        }
    }
    Ok(hash.finalize().to_vec())
}

fn reader(database: &Path) -> rusqlite::Result<Connection> {
    let mut connection = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.busy_handler(Some(busy))?;
    Ok(connection)
}

/// Hash One Span's Facts: Each Record's Position, Kind, Source Time and Bytes, Then Each Inline Sample Chunk.
fn leaf(connection: &Connection, scope: &str, through: i64, span: u64) -> Result<Option<[u8; 32]>> {
    let lower = (span << SPAN_BITS) as i64;
    let upper = lower.saturating_add((1 << SPAN_BITS) - 1).min(through);
    let mut hash = Sha256::new();
    let mut facts = 0_u64;
    let mut statement = connection.prepare_cached(
        "SELECT position,item,time_ns,data FROM storage_rows INDEXED BY storage_scope_position \
         WHERE kind=2 AND scope=?1 AND position BETWEEN ?2 AND ?3 ORDER BY position",
    )?;
    let mut rows = statement.query(params![scope, lower, upper])?;
    while let Some(row) = rows.next()? {
        let (ValueRef::Text(item) | ValueRef::Blob(item)) = row.get_ref(1)? else {
            return Err(Error::Invalid("Seal Execution: Store Each Fact With Its Kind".into()));
        };
        let data = row.get_ref(3)?.as_blob_or_null().map_err(rusqlite::Error::from)?.unwrap_or_default();
        hash.update(row.get::<_, i64>(0)?.to_le_bytes());
        hash.update((item.len() as u64).to_le_bytes());
        hash.update(item);
        hash.update(row.get::<_, Option<i64>>(2)?.unwrap_or_default().to_le_bytes());
        hash.update((data.len() as u64).to_le_bytes());
        hash.update(data);
        facts += 1;
    }
    drop(rows);
    let mut statement = connection.prepare_cached(
        "SELECT f.source,c.first,c.last,c.rows,c.start_ns,c.end_ns,c.offset,c.end,c.hash FROM arrow_chunks c \
         JOIN storage_stream_files f ON f.id=c.file WHERE f.scope=?1 AND c.first BETWEEN ?2 AND ?3 AND c.last<=?4 \
         ORDER BY f.source,c.first",
    )?;
    let columns = statement.column_count();
    let mut rows = statement.query(params![scope, lower, upper, through])?;
    while let Some(row) = rows.next()? {
        for column in 0..columns {
            match row.get_ref(column)? {
                ValueRef::Null => hash.update([0]),
                ValueRef::Integer(value) => {
                    hash.update([1]);
                    hash.update(value.to_le_bytes());
                }
                ValueRef::Real(value) => {
                    hash.update([2]);
                    hash.update(value.to_le_bytes());
                }
                ValueRef::Text(bytes) | ValueRef::Blob(bytes) => {
                    hash.update([3]);
                    hash.update((bytes.len() as u64).to_le_bytes());
                    hash.update(bytes);
                }
            }
        }
        facts += 1;
    }
    Ok((facts != 0).then(|| hash.finalize().into()))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use dokime_protocol::host::ExecutionOutcome;
    use dokime_protocol::model::{Import, Origin, Termination, origin};

    use crate::{DATABASE, EVIDENCE, Evidence, Execution, Result, Store};

    #[tokio::test(flavor = "multi_thread")]
    async fn a_seal_survives_restart_and_refuses_changed_evidence() -> Result<()> {
        let root = tempfile::tempdir()?;
        {
            let (store, _attached) = Store::open_attached(root.path()).await?;
            store.create(&Execution {
                identifier: "sealed".into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                ..Default::default()
            })?;
            let evidence = (0..64)
                .map(|index| Evidence {
                    kind: "log".into(),
                    payload: vec![index as u8; 512],
                    source_ns: index,
                    ..Default::default()
                })
                .collect::<Vec<_>>();
            store.append_all("sealed", &evidence).await?;
            store.close("sealed", Termination::Completed, ExecutionOutcome::default()).await?;
            store.seal("sealed", Default::default())?;
            assert!(!store.cut("sealed")?.seal.is_empty());
        }
        {
            let (store, _attached) = Store::open_attached(root.path()).await?;
            assert_eq!(store.read("sealed")?.evidence.len(), 64);
        }
        // A Seal From Before Tree Seals Still Verifies Its Evidence.
        let database = root.path().join(EVIDENCE).join(DATABASE);
        {
            let connection = rusqlite::Connection::open(&database)?;
            let sequential = super::sequential_digest(&connection, "sealed")?;
            connection.execute("UPDATE executions SET seal=?1 WHERE id='sealed'", [&sequential])?;
        }
        {
            let (store, _attached) = Store::open_attached(root.path()).await?;
            assert_eq!(store.cut("sealed")?.seal.len(), 32);
        }
        rusqlite::Connection::open(&database)?.execute(
            "UPDATE storage_rows SET data=x'00' WHERE rowid=(SELECT rowid FROM storage_rows WHERE kind=2 AND scope='execution/sealed' ORDER BY position DESC LIMIT 1)",
            [],
        )?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        assert!(store.cut("sealed").is_err());
        Ok(())
    }
}
