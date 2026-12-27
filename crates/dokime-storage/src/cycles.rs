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
use prost_types::Timestamp;
use rusqlite::{OptionalExtension, params};

// Local Imports
use crate::ExecutionState;
use crate::{Error, Result, Store, records};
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
    pub async fn seal_unstarted(&self, execution: &str, at: Timestamp) -> Result<()> {
        let cut = self.cut(execution)?;
        if cut.state != ExecutionState::Open || cut.frontier != 0 {
            return Err(Error::Invalid("Seal Execution as Not Run: Select Evidence That Has Never Started".into()));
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
        )
        .await?;
        self.seal(execution, at)
    }
    /// When an Execution Began: the Receipt of Its First Fact.
    pub fn execution_started(&self, execution: &str) -> Result<Option<i64>> {
        self.edge(execution, false)
    }
    pub fn execution_times(&self, execution: &str) -> Result<(Option<i64>, Option<i64>)> {
        Ok((self.edge(execution, false)?, self.edge(execution, true)?))
    }
    fn edge(&self, execution: &str, latest: bool) -> Result<Option<i64>> {
        let selection = records::Selection {
            limit: Some(1),
            latest,
            ..records::Selection::all(execution, i64::MAX as u64)
        };
        Ok(records::read(&*self.reader()?, &selection)?.first().map(|entry| entry.receipt_ns))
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
