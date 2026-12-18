/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Revisioned Execution Values and Retained Read Positions

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;

// Third Party Imports
use harmos_protocol::model::History;
use harmos_protocol::model::Position;
use harmos_protocol::model::Receipt;
use prost::Message;
use rusqlite::Connection;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

// Local Imports
use crate::{Error, Evidence, Result, Store, records};

use dokime_protocol::model::TraceabilityEntry;
use harmos_protocol::model::Declarations;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct ResourceValue {
    pub payload: Vec<u8>,
    pub revision: Vec<u8>,
    pub resolved_at: Position,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// The Fact a Request Already Admitted, With Its Receipt; a Changed Fingerprint Is a Conflict.
    pub fn requested_evidence(
        &self, execution: &str, operation: &str, request_id: &str, fingerprint: &[u8],
    ) -> Result<Option<(Evidence, Receipt)>> {
        let Some(saved) = records::requested(&*self.reader()?, execution, &records::request(operation, request_id))? else {
            return Ok(None);
        };
        if saved.fingerprint != records::fingerprint(fingerprint) {
            return Err(Error::Conflict(format!("{operation}: Use a New Request ID for Changed Content")));
        }
        let receipt = self.receipt(request_id, execution, saved.evidence.position);
        Ok(Some((saved.evidence, receipt)))
    }
    pub fn resource_value(&self, execution: &str, resource: &str, at: Option<&Position>) -> Result<ResourceValue> {
        let connection = self.reader()?;
        let frontier = self.readable_position(&connection, execution)?;
        resolve_value(&connection, &self.identity, execution, resource, at, frontier)
    }

    /// Read Immutable Frozen Descriptors at an Issued Execution Cut.
    pub fn execution_schemas(&self, execution: &str, at: Option<&Position>) -> Result<ResourceValue> {
        let connection = self.reader()?;
        let transaction = connection.unchecked_transaction()?;
        let frontier = self.readable_position(&transaction, execution)?;
        let mut value = resolve_value(&transaction, &self.identity, execution, "schemas", at, frontier)?;
        let payload: Vec<u8> = transaction.query_row("SELECT payload FROM executions WHERE id=?1", [execution], |row| row.get(0))?;
        let execution = crate::Execution::decode(payload.as_slice())?;
        let catalog = Declarations::decode(execution.catalog.as_slice())?;
        value.payload = catalog.types.unwrap_or_default().encode_to_vec();
        value.revision = Sha256::digest(&value.payload).to_vec();
        Ok(value)
    }

    /// One Page of the Sets of a Resource Kind After `after` Through `through`.
    pub fn resource_events(&self, execution: &str, kind: &str, after: u64, through: u64, limit: NonZeroUsize) -> Result<Vec<Evidence>> {
        let selection = records::Selection {
            execution,
            kinds: &[kind],
            after,
            through,
            limit: Some(limit.get()),
            latest: false,
        };
        records::read(&*self.reader()?, &selection)
    }

    /// The Start of the Attempt a Fact Was Admitted In, Walking Attempt Starts Back From It.
    pub fn attempt_start(&self, execution: &str, evidence: &Evidence) -> Result<Option<Evidence>> {
        let connection = self.reader()?;
        let mut through = evidence.position;
        loop {
            let selection = records::Selection {
                execution,
                kinds: &["attempt:start"],
                after: 0,
                through,
                limit: Some(64),
                latest: true,
            };
            let page = records::read(&connection, &selection)?;
            let Some(last) = page.last() else {
                return Ok(None);
            };
            through = last.position - 1;
            if let Some(start) = page
                .into_iter()
                .find(|start| start.step == evidence.step && start.operation == evidence.operation && start.attempt == evidence.attempt)
            {
                return Ok(Some(start));
            }
        }
    }

    pub fn execution_identifier_page(&self, cycle: Option<&str>, after: &str, maximum: NonZeroUsize) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let sql = if cycle.is_some() {
            "SELECT id FROM executions WHERE cycle=?1 AND id>?2 ORDER BY id LIMIT ?3"
        } else {
            "SELECT id FROM executions WHERE ?1 IS NULL AND id>?2 ORDER BY id LIMIT ?3"
        };
        let mut statement = connection.prepare(sql)?;
        Ok(statement
            .query_map(params![cycle, after, maximum.get() as i64], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    /// Replace a Resource's Value If It Is Still at the Expected Revision, Once per Request.
    pub async fn set_resource_value(
        &self, execution: &str, resource: &str, expected_revision: &[u8], request_id: &str, evidence: Evidence,
    ) -> Result<(ResourceValue, Receipt)> {
        if request_id.is_empty() || expected_revision.len() != 8 {
            return Err(Error::Invalid(format!("Set {resource}: Supply a Request ID and the Revision from Get")));
        }
        let mut digest = Sha256::new();
        digest.update(expected_revision);
        if evidence.kind == "traceability" {
            let mut value = TraceabilityEntry::decode(evidence.payload.as_slice())?;
            let attributes = value.metadata.as_mut().map(|metadata| std::mem::take(&mut metadata.attributes)).unwrap_or_default();
            let payload = value.encode_to_vec();
            digest.update((payload.len() as u64).to_be_bytes());
            digest.update(payload);
            for (key, value) in attributes.into_iter().collect::<std::collections::BTreeMap<_, _>>() {
                digest.update((key.len() as u64).to_be_bytes());
                digest.update(key.as_bytes());
                let payload = value.encode_to_vec();
                digest.update((payload.len() as u64).to_be_bytes());
                digest.update(payload);
            }
        } else {
            digest.update(&evidence.payload);
        }
        let fingerprint = digest.finalize().to_vec();
        let request = records::request(resource, request_id);
        let _serial = self.requests.lock(format!("{execution}\n{resource}")).await;
        let replay = records::requested(&*self.reader()?, execution, &request)?;
        let position = if let Some(replay) = replay {
            if replay.fingerprint != fingerprint {
                return Err(Error::Conflict(format!("Set {resource}: Use a New Request ID for a Changed Value")));
            }
            replay.evidence.position
        } else {
            {
                let connection = self.reader()?;
                crate::store::require_open(&connection, execution)?;
                let current = records::resource(&connection, execution, &evidence.kind, resource, i64::MAX as u64)?;
                if current.map_or(0, |current| current.evidence.position).to_be_bytes() != expected_revision {
                    return Err(Error::Conflict(format!("Set {resource}: Get Again and Retry the Revision")));
                }
            }
            let input = records::input(execution, &evidence, Some((request, &fingerprint)), resource)?;
            let through = self.storage()?.append_records(vec![input]).await?;
            self.saved(&through).await?;
            self.committed([evidence.kind.as_str()]);
            through.sequence
        };
        drop(_serial);
        let receipt = self.receipt(request_id, execution, position);
        let value = self.resource_value(execution, resource, receipt.durable_at.as_ref())?;
        Ok((value, receipt))
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn resolve_value(
    connection: &Connection, identity: &str, execution: &str, resource: &str, at: Option<&Position>, frontier: u64,
) -> Result<ResourceValue> {
    connection
        .query_row("SELECT 1 FROM executions WHERE id=?1", [execution], |_| Ok(()))
        .optional()?
        .ok_or_else(|| Error::NotFound(format!("Get {resource}: Select an Existing Execution")))?;
    let history = History {
        store: identity.to_owned(),
        epoch: execution.into(),
    };
    let sequence = if let Some(at) = at {
        if at.history.as_ref() != Some(&history) || at.sequence > frontier {
            return Err(Error::Invalid(format!("Get {resource}: Use a Returned Position or the Execution Seal")));
        }
        at.sequence
    } else {
        frontier
    };
    // A Resource's Sets Are Facts of the Kind Its Name Begins With.
    let kind = resource.split('/').next().unwrap_or(resource);
    let saved = records::resource(connection, execution, kind, resource, sequence)?;
    let (revision, payload) = saved.map(|saved| (saved.evidence.position, saved.evidence.payload)).unwrap_or_default();
    Ok(ResourceValue {
        payload,
        revision: revision.to_be_bytes().to_vec(),
        resolved_at: Position { history: Some(history), sequence },
    })
}

/* === Tests === */
