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

// Third Party Imports
use prost::Message;
use rusqlite::{OptionalExtension, params};

// Local Imports
use crate::{Error, Evidence, Execution, ExecutionCut, ExecutionState, Result, Store, records};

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
    /// Read Only the Fields Needed to Admit an Edit, Without Loading the Execution or Verifying Its Evidence.
    pub fn execution_owner(&self, execution: &str) -> Result<(String, ExecutionState)> {
        let (cycle, state) = self
            .reader()?
            .query_row("SELECT cycle,state FROM executions WHERE id=?1", [execution], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("Inspect Execution: Select an Existing Execution {execution}")))?;
        Ok((cycle, ExecutionState::stored(state)?))
    }

    /// The Original Scope of a Staged or Published File, Even Before Publication Adds a File Row.
    pub fn file_scope(&self, id: &str) -> Result<Option<String>> {
        Ok(self.reader()?.query_row("SELECT scope FROM storage_files WHERE id=?1", [id], |row| row.get(0)).optional()?.flatten())
    }

    // Host Startup Verifies Seals; Client Reads Capture Metadata Without Rehashing Streams.
    pub fn metadata(&self, execution: &str) -> Result<ExecutionCut> {
        let connection = self.reader()?;
        let (state, payload, seal): (i32, Vec<u8>, Vec<u8>) =
            connection.query_row("SELECT state,payload,seal FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        Ok(ExecutionCut {
            execution: Execution::decode(payload.as_slice())?,
            state: ExecutionState::stored(state)?,
            seal,
            frontier: self.readable_position(&connection, execution)?,
        })
    }
    /// An Execution's State and Saved Frontier, Read Without Decoding Its Definition.
    pub fn frontier(&self, execution: &str) -> Result<(ExecutionState, u64)> {
        let connection = self.reader()?;
        let state = connection.query_row("SELECT state FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        Ok((ExecutionState::stored(state)?, self.readable_position(&connection, execution)?))
    }
    pub fn cycle_evidence_frontier(&self, cycle: &str) -> Result<u64> {
        let last: Option<i64> = self.reader()?.query_row(
            "SELECT MAX((SELECT MAX(position) FROM storage_rows INDEXED BY storage_scope_position WHERE kind=2 AND scope='execution/'||x.id)) FROM executions x WHERE cycle=?1",
            [cycle],
            |row| row.get(0),
        )?;
        Ok(last.unwrap_or(0) as u64)
    }
    /// Records, and Logs When Selected, Between Two Storage Positions, Oldest or Newest First.
    pub fn evidence_entries(
        &self, owner: EvidenceOwner<'_>, after: u64, through: u64, limit: NonZeroUsize, latest: bool, logs: bool,
    ) -> Result<Vec<(u64, String, Evidence)>> {
        let connection = self.reader()?;
        let (_, owned, owner) = owner.selection();
        let kinds = if logs { "(item GLOB 'record/*' OR item='log')" } else { "item GLOB 'record/*'" };
        let order = if latest { "DESC" } else { "ASC" };
        let mut query = connection.prepare_cached(&format!(
            "SELECT position,scope,item,data FROM storage_rows WHERE kind=2 AND schema_key=?5 AND scope IN (SELECT 'execution/'||id FROM ({owned})) AND {kinds} AND position>?1 AND position<=?2 ORDER BY position {order} LIMIT ?3",
            owned = owned.replace("?1", "?4")
        ))?;
        let rows = query
            .query_map(params![after as i64, through as i64, limit.get() as i64, owner, records::schema_text()], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, Vec<u8>>(3)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(position, scope, item, data)| {
                let execution = scope.strip_prefix("execution/").unwrap_or(&scope).to_owned();
                Ok((position as u64, execution, records::decode(position, &item, &data)?.evidence))
            })
            .collect()
    }
    /// The Newest Record or Log of Each Kind Through a Storage Position, With How Many Its Execution Holds Through It.
    pub fn evidence_tallies(&self, owner: EvidenceOwner<'_>, through: u64) -> Result<Vec<(u64, u64, String, Evidence)>> {
        let connection = self.reader()?;
        let executions = match owner {
            EvidenceOwner::Execution(execution) => vec![execution.to_owned()],
            EvidenceOwner::Cycle(cycle) => {
                let mut query = connection.prepare_cached("SELECT id FROM executions WHERE cycle=?1")?;
                query.query_map([cycle], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?
            }
        };
        let mut tallies = Vec::new();
        for execution in executions {
            // Each Execution's Kinds Are Skipped Through Its Scope Index, So the Tally Never Walks Its Facts.
            for kind in records::kinds(&connection, &execution)? {
                if !kind.starts_with("record:") && kind != "log" {
                    continue;
                }
                let selection = records::Selection {
                    execution: &execution,
                    kinds: &[kind.as_str()],
                    after: 0,
                    through,
                    limit: Some(1),
                    latest: true,
                };
                let Some(newest) = records::read(&connection, &selection)?.pop() else {
                    continue;
                };
                let ordinal = records::ordinal(&connection, &execution, &kind, newest.position)?;
                tallies.push((newest.position, ordinal, execution.clone(), newest));
            }
        }
        tallies.sort_by_key(|(position, ..)| *position);
        Ok(tallies)
    }
    /// How Many Pieces of Evidence of Its Kind Its Execution Held When This One Was Appended.
    pub fn evidence_ordinal(&self, execution: &str, position: u64) -> Result<u64> {
        let connection = self.reader()?;
        let evidence = records::at(&connection, execution, position)?
            .ok_or_else(|| crate::Error::NotFound(format!("Read Evidence: Select Saved Evidence at {position}")))?;
        records::ordinal(&connection, execution, &evidence.kind, position)
    }
}

impl EvidenceOwner<'_> {
    /// The Evidence Column Naming the Owner, the Query Listing Its Executions, and the Owner's Identity.
    fn selection(&self) -> (&'static str, &'static str, &str) {
        match self {
            Self::Cycle(cycle) => ("cycle", "SELECT id FROM executions WHERE cycle=?1", cycle),
            Self::Execution(execution) => ("execution", "SELECT ?1 AS id", execution),
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
