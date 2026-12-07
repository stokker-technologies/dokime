/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bounded Client Evidence Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;
use std::sync::atomic::Ordering;

// Third Party Imports
use prost::Message;
use rusqlite::{StatementStatus, params};
use tokio::sync::watch::Receiver;

// Local Imports
use crate::{Evidence, Execution, ExecutionCut, ExecutionState, Result, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/// Whose Records a Store-Ordered Read Selects.
#[derive(Clone, Copy, Debug)]
pub enum EvidenceOwner<'a> {
    Cycle(&'a str),
    Execution(&'a str),
}

/* === Traits === */

/* === Implementations === */

impl Store {
    // Host Startup Verifies Seals; Client Reads Capture Metadata Without Rehashing Streams.
    pub fn metadata(&self, execution: &str) -> Result<ExecutionCut> {
        let connection = self.lock()?;
        let (state, payload, seal): (i32, Vec<u8>, Vec<u8>) =
            connection.query_row("SELECT state,payload,seal FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        Ok(ExecutionCut {
            execution: Execution::decode(payload.as_slice())?,
            state: ExecutionState::stored(state)?,
            seal,
            frontier: crate::store::saved_position(&connection, execution)?,
        })
    }
    /// An Execution's State and Saved Frontier, Read Without Decoding Its Definition.
    pub fn frontier(&self, execution: &str) -> Result<(ExecutionState, u64)> {
        let connection = self.lock()?;
        let state = connection.query_row("SELECT state FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        Ok((ExecutionState::stored(state)?, crate::store::saved_position(&connection, execution)?))
    }
    pub fn subscribe(&self) -> Receiver<u64> {
        self.changed.subscribe()
    }
    pub fn execution_evidence_frontier(&self, execution: &str) -> Result<u64> {
        Ok(self.lock()?.query_row(
            "SELECT COALESCE((SELECT rowid FROM evidence WHERE execution=?1 ORDER BY position DESC LIMIT 1),0)",
            [execution],
            |row| row.get::<_, i64>(0),
        )? as u64)
    }
    pub fn cycle_evidence_frontier(&self, cycle: &str) -> Result<u64> {
        Ok(self.lock()?.query_row("SELECT COALESCE(MAX((SELECT rowid FROM evidence WHERE execution=x.id ORDER BY position DESC LIMIT 1)),0) FROM executions x WHERE cycle=?1",[cycle],|row|row.get::<_,i64>(0))? as u64)
    }
    pub fn evidence_frontier(&self) -> Result<u64> {
        Ok(self.lock()?.query_row("SELECT COALESCE(MAX(rowid),0) FROM evidence", [], |row| row.get::<_, i64>(0))? as u64)
    }
    /// Records, and Logs When Selected, Between Two Store Sequences, Oldest or Newest First.
    pub fn evidence_entries(
        &self, owner: EvidenceOwner<'_>, after: u64, through: u64, limit: NonZeroUsize, latest: bool, logs: bool,
    ) -> Result<Vec<(u64, String, Evidence)>> {
        let connection = self.lock()?;
        let (column, _, owner) = owner.selection();
        // Records Seek Past the Cursor Through Their Owner's Index; Logs Have None, So Reads With Them Walk Store Order.
        let selection = if logs {
            format!("+{column}=?4 AND (kind GLOB 'record:*' OR kind='log')")
        } else {
            format!("{column}=?4 AND kind GLOB 'record:*'")
        };
        let order = if latest { "DESC" } else { "ASC" };
        let mut query = connection.prepare(&format!(
            "SELECT rowid,execution,payload FROM evidence WHERE {selection} AND rowid>?1 AND rowid<=?2 ORDER BY rowid {order} LIMIT ?3"
        ))?;
        let rows = query
            .query_map(params![after as i64, through as i64, limit.get() as i64, owner], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, Vec<u8>>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.evidence_steps.fetch_add(query.get_status(StatementStatus::VmStep) as u64, Ordering::Relaxed);
        rows.into_iter().map(|(position, execution, bytes)| Ok((position as u64, execution, Evidence::decode(bytes.as_slice())?))).collect()
    }
    /// The Newest Record or Log of Each Kind Through a Store Sequence, With How Many Its Execution Holds Through It.
    pub fn evidence_tallies(&self, owner: EvidenceOwner<'_>, through: u64) -> Result<Vec<(u64, u64, String, Evidence)>> {
        let connection = self.lock()?;
        let (_, owned, owner) = owner.selection();
        // Each Execution's Kinds Are Skipped Through Its Kind Index, So the Tally Never Walks Its Evidence.
        let mut query = connection.prepare(&format!(
            "WITH RECURSIVE owned(id) AS ({owned}),
                kinds(execution,kind) AS (SELECT id,(SELECT MIN(kind) FROM evidence WHERE execution=owned.id) FROM owned
                    UNION ALL SELECT execution,(SELECT MIN(kind) FROM evidence WHERE execution=kinds.execution AND kind>kinds.kind) FROM kinds WHERE kind IS NOT NULL)
            SELECT e.rowid,e.ordinal,e.execution,e.payload FROM kinds JOIN evidence e ON e.rowid=(SELECT rowid FROM evidence INDEXED BY evidence_kind_position
                WHERE execution=kinds.execution AND kind=kinds.kind AND rowid<=?2 ORDER BY position DESC LIMIT 1)
            WHERE kinds.kind GLOB 'record:*' OR kinds.kind='log'"
        ))?;
        let rows = query
            .query_map(params![owner, through as i64], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?, row.get::<_, Vec<u8>>(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.evidence_steps.fetch_add(query.get_status(StatementStatus::VmStep) as u64, Ordering::Relaxed);
        rows.into_iter()
            .map(|(sequence, ordinal, execution, bytes)| {
                Ok((sequence as u64, ordinal as u64, execution, Evidence::decode(bytes.as_slice())?))
            })
            .collect()
    }
    /// How Many Pieces of Evidence of Its Kind Its Execution Held When This One Was Appended.
    pub fn evidence_ordinal(&self, execution: &str, position: u64) -> Result<u64> {
        Ok(self.lock()?.query_row(
            "SELECT ordinal FROM evidence WHERE execution=?1 AND position=?2",
            params![execution, position as i64],
            |row| row.get::<_, i64>(0),
        )? as u64)
    }
    /// SQLite Steps This Store and Its Read Sessions Spent Reading Records.
    pub fn evidence_steps(&self) -> u64 {
        self.evidence_steps.load(Ordering::Relaxed)
    }
}

impl EvidenceOwner<'_> {
    /// The Evidence Column Naming the Owner, the Query Listing Its Executions, and the Owner's Identity.
    fn selection(&self) -> (&'static str, &'static str, &str) {
        match self {
            Self::Cycle(cycle) => ("cycle", "SELECT id FROM executions WHERE cycle=?1", cycle),
            Self::Execution(execution) => ("execution", "SELECT ?1", execution),
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
