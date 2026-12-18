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
use harmos_protocol::model::History;
use prost::Message;
use rusqlite::{OptionalExtension, params};

// Local Imports
use crate::{Error, Execution, Result, Store};
use dokime_protocol::host::ExecutionsDeleteResponse;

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
        let payload: Option<Vec<u8>> = self
            .reader()?
            .query_row("SELECT payload FROM executions WHERE id=?1 AND state=2 AND seal=?2", params![execution, expected], |row| row.get(0))
            .optional()?;
        let verified = match payload {
            Some(payload) => self.verify_seal(execution, &payload, expected)?,
            None => false,
        };
        self.remove(execution, |transaction, state, _, seal| {
            if !verified || state != 2 || seal != expected {
                return Err(Error::Invalid("Delete Execution: Inspect Its Current Seal Before Deleting".into()));
            }
            transaction
                .execute("INSERT INTO deletions VALUES (?1,?2,?3,?4)", params![request, execution, seal, response.encode_to_vec()])?;
            Ok(())
        })
    }
    /// Remove What an Interrupted Import Stored, So Its Archive Imports Again From the Start.
    ///
    /// An import records the origin's provenance when it begins and seals last, so only an unsealed execution with
    /// provenance qualifies. Its native content is the caller's to delete with the execution's scope.
    pub fn discard_import(&self, execution: &str) -> Result<()> {
        self.close_streams(execution)?;
        self.remove(execution, |_, state, payload, _| {
            if state == 2 || Execution::decode(payload)?.provenance.is_none() {
                return Err(Error::Invalid(format!("Discard Import: Execution {execution} Is Not an Interrupted Import")));
            }
            Ok(())
        })
    }
    /// The Imports a Failure or Restart Interrupted Before They Sealed.
    pub fn interrupted_imports(&self) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare("SELECT id,payload FROM executions WHERE state!=2")?;
        let unsealed = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)))?;
        let mut interrupted = Vec::new();
        for row in unsealed {
            let (identifier, payload) = row?;
            if Execution::decode(payload.as_slice())?.provenance.is_some() {
                interrupted.push(identifier);
            }
        }
        Ok(interrupted)
    }
    /// Remove One Execution's Rows Once `admit` Accepts Its State, Payload and Seal, Retiring Every Read Cut Over It.
    fn remove(&self, execution: &str, admit: impl FnOnce(&rusqlite::Transaction<'_>, i32, &[u8], &[u8]) -> Result<()>) -> Result<()> {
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
        let (state, payload, seal): (i32, Vec<u8>, Vec<u8>) =
            transaction.query_row("SELECT state,payload,seal FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })?;
        admit(&transaction, state, &payload, &seal)?;
        transaction
            .execute("DELETE FROM administration WHERE substr(id,1,length(?1))=?1", [crate::plot_windows::ranks_prefix(execution)])?;
        let removed = crate::store::Tally::read(&transaction, Some(execution))?;
        transaction.execute("DELETE FROM streams WHERE execution=?1", [execution])?;
        transaction.execute("DELETE FROM executions WHERE id=?1", [execution])?;
        // A Global Read Cut Cannot Silently Lose a Deleted History.
        let history = History {
            store: self.identity.to_string(),
            epoch: uuid::Uuid::now_v7().to_string(),
        };
        transaction.execute("UPDATE administration SET payload=?1 WHERE id='evidence-read-history'", [history.encode_to_vec()])?;
        transaction.commit()?;
        let prefix = crate::plot_windows::ranks_prefix(execution);
        self.ranks.lock().map_err(|_| Error::Data("restart after the rank cache lock failed"))?.forget(&prefix);
        self.verified.lock().map_err(|_| Error::Data("restart after the seal verification lock failed"))?.remove(execution);
        self.tally.send_modify(|tally| tally.remove(&removed));
        self.evidence_changed();
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
