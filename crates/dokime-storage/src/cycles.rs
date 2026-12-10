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
use crate::{Error, Evidence, Execution, Result, Store};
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
    pub fn bind_executions(&self, cycle: &str, executions: &[(Execution, String, String)]) -> Result<()> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction()?;
        for (execution, case, label) in executions {
            transaction.execute(
                "INSERT INTO executions VALUES (?1,?2,0,?3,X'')",
                params![execution.identifier, cycle, execution.encode_to_vec()],
            )?;
            transaction.execute("INSERT INTO bindings VALUES (?1,?2,?3,0)", params![execution.identifier, case, label])?;
        }
        transaction.commit()?;
        Ok(())
    }
    pub fn execution_presentation(&self, execution: &str) -> Result<(String, String, bool)> {
        Ok(self
            .lock()?
            .query_row("SELECT case_id,label,archived FROM bindings WHERE execution=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?
            .unwrap_or_default())
    }
    pub fn set_execution_presentation(&self, execution: &str, label: Option<&str>, archived: Option<bool>) -> Result<()> {
        self.read(execution)?;
        let (case, previous_label, previous_archived) = self.execution_presentation(execution)?;
        self.lock()?.execute("INSERT INTO bindings VALUES (?1,?2,?3,?4) ON CONFLICT(execution) DO UPDATE SET label=excluded.label,archived=excluded.archived", params![execution,case,label.unwrap_or(&previous_label),archived.unwrap_or(previous_archived)])?;
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
