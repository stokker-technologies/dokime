/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Issued Durable Positions for Shared Evidence Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::History;
use harmos_protocol::model::Position;
use prost::Message;

// Local Imports
use crate::{Error, Result, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn evidence_position(&self, at: Option<&Position>) -> Result<Position> {
        resolve(&*self.reader()?, at)
    }

    /// The Position Through an Execution's Last Saved Fact or Sample: a Settled Execution Reads at One Stable Cut,
    /// However Far the Shared Sequence Moves On.
    pub fn execution_evidence_position(&self, execution: &str) -> Result<Position> {
        let connection = self.reader()?;
        let mut position = resolve(&connection, None)?;
        position.sequence = position.sequence.min(crate::store::saved_position(&connection, execution)?);
        Ok(position)
    }

    /// The Current Evidence Position, Read Without Issuing It.
    pub fn current_evidence_position(&self) -> Result<Position> {
        resolve(&*self.reader()?, None)
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// The Storage Position Every Execution's Facts Share, Saved Through the Backend's Last Commit.
fn resolve(connection: &rusqlite::Connection, at: Option<&Position>) -> Result<Position> {
    let bytes: Vec<u8> =
        connection.query_row("SELECT payload FROM administration WHERE id='evidence-read-history'", [], |row| row.get(0))?;
    let history = History::decode(bytes.as_slice())?;
    let saved: String = connection.query_row("SELECT value FROM storage_meta WHERE name='saved'", [], |row| row.get(0))?;
    let sequence = saved.parse::<u64>().map_err(|_| Error::Invalid("Read Records: Restore Valid Storage Sequencing".into()))?;
    if let Some(at) = at {
        if at.history.as_ref() != Some(&history) || at.sequence > sequence {
            return Err(Error::Invalid("Read Records: Use a Returned Position; Resynchronize After History Deletion".into()));
        }
        return Ok(at.clone());
    }
    Ok(Position { history: Some(history), sequence })
}

/* === Tests === */
