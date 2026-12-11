/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycle Summaries as Native Objects

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;

// Third Party Imports
use harmos_operations::storage::{GetSchema, GetSchemaRequest};
use harmos_protocol::model::{FileReference, PageRequest, Receipt};
use harmos_runtime::storage::ObjectDefinition;
use harmos_runtime::storage::query::ObjectVersions;
use prost::Message;
use prost_types::Timestamp;
use uuid::Uuid;

// Local Imports
use crate::host::Context;
use crate::host::storage::administration::{get_object, set_object};
use crate::lifecycle::rows;
use crate::{Error, Result};
use dokime_protocol::host::{CyclePhase, CycleStatus, CycleSummary};
use dokime_protocol::model::Metadata;
use dokime_storage::persisted::Scope;
use dokime_storage::persisted::bindings::Protobuf;
use dokime_storage::persisted::shapes::Cycle;

/* === Constants === */

/// Concurrent Saves of One Cycle Retry This Often Before Reporting the Conflict.
const SAVE_ATTEMPTS: usize = 4;

const METADATA: &str = "dokime.model.v1.Metadata";

/* === Public Functions === */

/// The Saved Cycle and Its Native Revision; Empty for a Cycle Never Saved.
pub async fn revision(context: &Context, id: &str) -> Result<(Option<CycleSummary>, Vec<u8>)> {
    let (saved, revision, _) = get_object::<Cycle>(context, id, None).await?;
    Ok((saved.map(|saved| summary(saved, bound(context)?)).transpose()?, revision))
}
pub async fn get(context: &Context, id: &str) -> Result<Option<CycleSummary>> {
    Ok(revision(context, id).await?.0)
}
pub async fn list(context: &Context) -> Result<Vec<CycleSummary>> {
    let bytes = bound(context)?;
    // The Shape Registers With the First Saved Cycle; Before That There Is Nothing to List.
    let schema = ObjectDefinition::of::<Cycle>().schema().map_err(|source| Error::Invalid(format!("List Cycles: {source}")))?;
    if !context.storage::<GetSchema>(GetSchemaRequest { key: Some(schema), at: None }).await?.exists {
        return Ok(Vec::new());
    }
    let mut cycles = Vec::new();
    let mut at = None;
    let mut token = String::new();
    loop {
        let page = PageRequest {
            page_size: context.settings.page_items as u32,
            page_token: token,
            ..Default::default()
        };
        let response = rows::list::<Cycle>(&context.operations, None, ObjectVersions::Latest, at, page).await?;
        for saved in rows::decode::<Cycle>(&response, bytes)? {
            cycles.push(summary(saved, bytes)?);
        }
        at = response.resolved_at;
        token = response.next_page_token;
        if token.is_empty() {
            return Ok(cycles);
        }
    }
}
/// Replace a Cycle's Persisted State; the Last Save Wins, as Each Caller Writes a Complete Value.
/// Save a Cycle; the Receipt Names the Position Its Write Was Accepted At.
pub async fn save(context: &Context, cycle: &CycleSummary) -> Result<Receipt> {
    let value = stored(cycle, bound(context)?)?;
    for _ in 0..SAVE_ATTEMPTS {
        let (_, expected, _) = get_object::<Cycle>(context, &cycle.cycle_id, None).await?;
        match set_object(context, &cycle.cycle_id, &value, expected, &Uuid::now_v7().to_string()).await {
            Err(Error::Conflict(_)) => continue,
            saved => return saved.map(|(_, _, receipt)| receipt),
        }
    }
    Err(Error::Conflict("Save Cycle: Retry After Concurrent Changes Settle".into()))
}
/// Mark Cycles Left Sealing by a Previous Host Run as Failed So Their Seal Can Be Retried.
pub async fn recover(context: &Context) -> Result<()> {
    for mut cycle in list(context).await? {
        if !cycle.sealed && cycle.phase == CyclePhase::Sealing as i32 {
            cycle.phase = CyclePhase::SealFailed as i32;
            cycle.seal_failure = Some("Seal Cycle: Host Restarted Before Evidence Retention Completed; Retry Seal".into());
            save(context, &cycle).await?;
        }
    }
    Ok(())
}

/* === Private Functions === */

fn bound(context: &Context) -> Result<NonZeroUsize> {
    NonZeroUsize::new(context.settings.message_bytes).ok_or_else(|| Error::Bound("Read Cycle: Configure a Message Bound".into()))
}
fn stored(cycle: &CycleSummary, bytes: NonZeroUsize) -> Result<Cycle> {
    let metadata = Protobuf::product(METADATA, &cycle.metadata.clone().unwrap_or_default(), bytes)?;
    let mut value = Cycle::open(cycle.cycle_id.clone(), Scope::Cycle(&cycle.cycle_id).identifier()?, metadata);
    value.sealed = cycle.sealed;
    value.phase = cycle.phase;
    value.paused = cycle.status == CycleStatus::Paused as i32;
    value.archived = cycle.archived;
    value.continue_automatically = cycle.continue_automatically;
    value.created_ns = cycle.created_at.as_ref().map(nanoseconds);
    value.started_ns = cycle.started_at.as_ref().map(nanoseconds);
    value.updated_ns = cycle.updated_at.as_ref().map(nanoseconds);
    value.seal_failure = cycle.seal_failure.clone();
    value.rerun_of = cycle.rerun_of.clone();
    value.report_file = cycle.report_file.as_ref().map(Message::encode_to_vec).unwrap_or_default();
    value.archive_file = cycle.evidence_file.as_ref().map(Message::encode_to_vec).unwrap_or_default();
    Ok(value)
}
fn summary(saved: Cycle, bytes: NonZeroUsize) -> Result<CycleSummary> {
    if saved.metadata.message != METADATA {
        return Err(Error::Precondition("Read Cycle: Restore Its Frozen Metadata".into()));
    }
    saved.metadata.decode(bytes)?;
    let file = |bytes: &[u8]| (!bytes.is_empty()).then(|| FileReference::decode(bytes)).transpose();
    Ok(CycleSummary {
        cycle_id: saved.key,
        // An Absent Label Round-Trips as Absent, Not as Empty Metadata.
        metadata: (!saved.metadata.payload.is_empty()).then(|| Metadata::decode(saved.metadata.payload.as_slice())).transpose()?,
        phase: saved.phase,
        status: if saved.paused { CycleStatus::Paused as i32 } else { CycleStatus::Ready as i32 },
        continue_automatically: saved.continue_automatically,
        created_at: saved.created_ns.map(timestamp),
        started_at: saved.started_ns.map(timestamp),
        updated_at: saved.updated_ns.map(timestamp),
        archived: saved.archived,
        sealed: saved.sealed,
        seal_failure: saved.seal_failure,
        rerun_of: saved.rerun_of,
        report_file: file(&saved.report_file)?,
        evidence_file: file(&saved.archive_file)?,
        ..Default::default()
    })
}
fn nanoseconds(at: &Timestamp) -> i64 {
    at.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(at.nanos))
}
fn timestamp(ns: i64) -> Timestamp {
    Timestamp {
        seconds: ns.div_euclid(1_000_000_000),
        nanos: ns.rem_euclid(1_000_000_000) as i32,
    }
}
