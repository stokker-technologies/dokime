/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycle and Execution Presentation

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;
use prost_types::Timestamp;
use rusqlite::{OptionalExtension, params};

// Local Imports
use crate::ExecutionState;
use crate::{Error, Evidence, Result, Store};
use dokime_protocol::host::{ExecutionOutcome, UnevaluatedOutcome, execution_outcome};
use dokime_protocol::model::Termination;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn seal_unstarted(&self, execution: &str, at: Timestamp) -> Result<()> {
        let cut = self.cut(execution)?;
        if cut.state != ExecutionState::Open || cut.frontier != 0 {
            return Err(Error::Invalid(format!("Seal Execution {execution} as Not Run: Select Evidence That Has Never Started")));
        }
        self.close(
            execution,
            Termination::NotRun,
            ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome {
                    termination: Termination::NotRun as i32,
                    reason: "Cycle Sealed Before Execution Started".into(),
                })),
            },
        )?;
        self.seal(execution, at)
    }
    pub fn execution_times(&self, execution: &str) -> Result<(Option<i64>, Option<i64>)> {
        let connection = self.reader()?;
        let first: Option<Vec<u8>> = connection
            .query_row("SELECT payload FROM evidence WHERE execution=?1 ORDER BY position LIMIT 1", [execution], |row| row.get(0))
            .optional()?;
        let last: Option<Vec<u8>> = connection
            .query_row("SELECT payload FROM evidence WHERE execution=?1 ORDER BY position DESC LIMIT 1", [execution], |row| row.get(0))
            .optional()?;
        Ok((
            first.map(|bytes| Evidence::decode(bytes.as_slice()).map(|entry| entry.receipt_ns)).transpose()?,
            last.map(|bytes| Evidence::decode(bytes.as_slice()).map(|entry| entry.receipt_ns)).transpose()?,
        ))
    }
    pub fn execution_presentation(&self, execution: &str) -> Result<(String, String, bool)> {
        Ok(self
            .reader()?
            .query_row("SELECT case_id,label,archived FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?
            .unwrap_or_default())
    }
    pub fn set_execution_presentation(&self, execution: &str, label: Option<&str>, archived: Option<bool>) -> Result<()> {
        let changed = self.lock()?.execute(
            "UPDATE executions SET label=COALESCE(?2,label),archived=COALESCE(?3,archived) WHERE id=?1",
            params![execution, label, archived],
        )?;
        if changed == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows.into());
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
