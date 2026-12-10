/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// History

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;
use rusqlite::{OptionalExtension, params};

// Local Imports
use crate::{Error, Result, Store};
use dokime_protocol::host::ExecutionsDeleteResponse;
use harmos_protocol::model::History;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn deleted_execution(&self, request: &str, execution: &str) -> Result<Option<ExecutionsDeleteResponse>> {
        let saved: Option<(String, Vec<u8>)> = self
            .lock()?
            .query_row("SELECT execution,response FROM deletions WHERE request=?1", [request], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        let Some((previous, payload)) = saved else {
            return Ok(None);
        };
        if previous != execution {
            return Err(Error::Conflict("Delete Execution: Use a New Request ID for a Different Execution".into()));
        }
        Ok(Some(ExecutionsDeleteResponse::decode(payload.as_slice())?))
    }
    pub fn delete_sealed_execution(
        &self, request: &str, execution: &str, expected: &[u8], response: &ExecutionsDeleteResponse,
    ) -> Result<()> {
        let mut connection = self.lock()?;
        if self
            .snapshot_pins
            .lock()
            .map_err(|_| Error::Data("restart after the snapshot pin lock failed"))?
            .get(execution)
            .is_some_and(|count| *count > 0)
        {
            return Err(Error::Data("release retained Arrow snapshots before deleting this execution"));
        }
        let transaction = connection.transaction()?;
        let (state, seal): (i32, Vec<u8>) =
            transaction.query_row("SELECT state,seal FROM executions WHERE id=?1", [execution], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if state != 2 || seal != expected || crate::store::digest(&transaction, execution)? != seal {
            return Err(Error::Invalid("Delete Execution: Inspect Its Current Seal Before Deleting".into()));
        }
        transaction
            .execute("DELETE FROM administration WHERE substr(id,1,length(?1))=?1", [crate::plot_windows::ranks_prefix(execution)])?;
        transaction.execute("DELETE FROM record_fields WHERE execution=?1", [execution])?;
        transaction.execute("DELETE FROM resource_requests WHERE execution=?1", [execution])?;
        transaction.execute("DELETE FROM resource_values WHERE execution=?1", [execution])?;
        let removed = crate::store::Tally::read(&transaction, Some(execution))?;
        transaction.execute("DELETE FROM attempts WHERE execution=?1", [execution])?;
        transaction.execute("DELETE FROM evidence WHERE execution=?1", [execution])?;
        transaction.execute("INSERT INTO telemetry_garbage SELECT id FROM telemetry_files WHERE execution=?1", [execution])?;
        transaction
            .execute("DELETE FROM telemetry_previews WHERE file IN (SELECT id FROM telemetry_files WHERE execution=?1)", [execution])?;
        transaction
            .execute("DELETE FROM telemetry_batches WHERE file IN (SELECT id FROM telemetry_files WHERE execution=?1)", [execution])?;
        transaction.execute("DELETE FROM telemetry_files WHERE execution=?1", [execution])?;
        transaction.execute("DELETE FROM streams WHERE execution=?1", [execution])?;
        transaction.execute("DELETE FROM executions WHERE id=?1", [execution])?;
        transaction.execute("INSERT INTO deletions VALUES (?1,?2,?3,?4)", params![request, execution, seal, response.encode_to_vec()])?;
        // A Global Evidence Cut Cannot Silently Lose a Deleted History.
        let history = History {
            store: self.identity.to_string(),
            epoch: uuid::Uuid::now_v7().to_string(),
        };
        transaction.execute("UPDATE administration SET payload=?1 WHERE id='evidence-read-history'", [history.encode_to_vec()])?;
        transaction.commit()?;
        crate::telemetry::catalog::collect_garbage(self.database.parent().unwrap(), &connection)?;
        let prefix = crate::plot_windows::ranks_prefix(execution);
        self.ranks.lock().map_err(|_| Error::Data("restart after the rank cache lock failed"))?.retain(|key, _| !key.starts_with(&prefix));
        self.verified.lock().map_err(|_| Error::Data("restart after the seal verification lock failed"))?.remove(execution);
        self.tally.send_modify(|tally| tally.remove(&removed));
        self.evidence_changed();
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
