/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Record Ledger
//
// Every change a tester makes to a shared record (a cycle, a case, or a sealed execution's label or archived flag)
// is stamped with a hybrid logical clock and kept as one native object per field. Each host publishes the fields it
// changed last as one ledger file under its own folder, reads everyone else's, and keeps the newest version of each
// field: the highest clock wins, and the host identity breaks ties, so every host settles on the same values.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use super::transport::Transport;
use crate::host::Context;
use crate::host::storage::administration;
use crate::{Error, Result};
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::host::{CycleSummary, CyclesSealRequest, PlannedCase};
use dokime_protocol::plugin::SyncFile;
use dokime_storage::persisted::Scope;

/* === Constants === */

/// Where Each Field's Newest Version Is Kept Among the Host's Native Objects.
const PREFIX: &str = "sync/field/";
/// The Ledger File Each Host Publishes Under Its Own Folder.
pub const FILE: &str = "ledger.binpb";
/// How Often a Local Change Retries Against a Concurrent Change of the Same Field.
const ATTEMPTS: usize = 4;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Host's Field Versions, as Its Ledger File Holds Them.
#[derive(Clone, PartialEq, Message)]
pub struct Ledger {
    #[prost(message, repeated, tag = "1")]
    pub entries: Vec<Entry>,
}

/// The Newest Known Version of One Shared Field.
#[derive(Clone, PartialEq, Eq, Message)]
pub struct Entry {
    /// The Field, Such as `cycle/<id>/label`; a Bare `cycle/<id>` or `case/<id>` Holds the Record Itself.
    #[prost(string, tag = "1")]
    pub key: String,
    /// The Field's Value; an Empty Record Value Marks It Deleted.
    #[prost(bytes = "vec", tag = "2")]
    pub value: Vec<u8>,
    /// When It Changed, on the Hybrid Logical Clock.
    #[prost(uint64, tag = "3")]
    pub clock: u64,
    /// The Host That Changed It.
    #[prost(string, tag = "4")]
    pub host: String,
}

/// A Case as the Ledger Shares It: Its Cycle and Its Frozen Plan.
#[derive(Clone, PartialEq, Message)]
struct SharedCase {
    #[prost(string, tag = "1")]
    cycle: String,
    #[prost(bytes = "vec", tag = "2")]
    payload: Vec<u8>,
}

/// One Change a Tester Made Here, Before It Is Stamped.
pub struct Change {
    pub key: String,
    pub value: Vec<u8>,
}

/// What Exchanging Ledgers Settled.
#[derive(Default)]
pub struct Exchanged {
    /// How Many Fields Took Another Host's Newer Version.
    pub merged: u64,
}

/// How a Remote Version Landed Here.
enum Applied {
    /// The Local Record Now Holds It.
    Done,
    /// Its Record Has Not Arrived Yet, Such as an Execution Still Being Imported; Try Again Next Round.
    Waiting,
    /// A Change Made Here Since the Round Began Is Newer; It Stays and Is Shared Next Round.
    Stale,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Entry {
    /// Whether This Version Supersedes Another: the Later Clock Wins, Then the Greater Host.
    fn newer(&self, other: &Entry) -> bool {
        (self.clock, &self.host) > (other.clock, &other.host)
    }
}

impl Change {
    pub fn cycle(cycle: &CycleSummary) -> Self {
        let shared = CycleSummary {
            cycle_id: cycle.cycle_id.clone(),
            metadata: cycle.metadata.clone(),
            continue_automatically: cycle.continue_automatically,
            created_at: cycle.created_at,
            rerun_of: cycle.rerun_of.clone(),
            ..Default::default()
        };
        Self {
            key: format!("cycle/{}", cycle.cycle_id),
            value: shared.encode_to_vec(),
        }
    }

    pub fn cycle_label(cycle: &str, label: &str) -> Self {
        Self {
            key: format!("cycle/{cycle}/label"),
            value: label.as_bytes().to_vec(),
        }
    }

    pub fn cycle_archived(cycle: &str, archived: bool) -> Self {
        Self {
            key: format!("cycle/{cycle}/archived"),
            value: vec![u8::from(archived)],
        }
    }

    pub fn cycle_sealed(cycle: &str) -> Self {
        Self {
            key: format!("cycle/{cycle}/sealed"),
            value: vec![1],
        }
    }

    /// A Note on a Cycle; Notes on an Execution Travel in Its Archive.
    pub fn note(note: &OperatorNote) -> Self {
        Self {
            key: format!("note/{}", note.note_id),
            value: note.encode_to_vec(),
        }
    }

    pub fn case(cycle: &str, case: &PlannedCase) -> Self {
        let shared = SharedCase {
            cycle: cycle.into(),
            payload: case.encode_to_vec(),
        };
        Self {
            key: format!("case/{}", case.case_id),
            value: shared.encode_to_vec(),
        }
    }

    pub fn case_deleted(case: &str) -> Self {
        Self {
            key: format!("case/{case}"),
            value: Vec::new(),
        }
    }

    pub fn execution_label(execution: &str, label: &str) -> Self {
        Self {
            key: format!("execution/{execution}/label"),
            value: label.as_bytes().to_vec(),
        }
    }

    pub fn execution_archived(execution: &str, archived: bool) -> Self {
        Self {
            key: format!("execution/{execution}/archived"),
            value: vec![u8::from(archived)],
        }
    }
}

/* === Public Functions === */

/// Stamp Changes a Tester Made Here So Every Other Host Takes Them, Then Wake the Service to Share Them.
pub async fn record(context: &Context, changes: impl IntoIterator<Item = Change>) -> Result<()> {
    let host = &context.host.identity().backend_id;
    for change in changes {
        let mut attempt = 0;
        loop {
            let (saved, revision) = read(context, &change.key).await?;
            let clock = context.sync.issue(saved.as_ref().map_or(0, |saved| saved.clock), now(context));
            let entry = Entry {
                key: change.key.clone(),
                value: change.value.clone(),
                clock,
                host: host.clone(),
            };
            match write(context, &entry, revision).await {
                Err(Error::Conflict(_)) if attempt + 1 < ATTEMPTS => attempt += 1,
                written => break written?,
            }
        }
        context.sync.edited(&change.key);
    }
    context.sync.wake();
    Ok(())
}

/// Stamp Every Cycle and Case This Host Holds the First Time It Keeps a Ledger, So Records Made Before Sync Are Shared.
async fn adopt(context: &Context) -> Result<()> {
    let mut changes = Vec::new();
    for cycle in crate::host::cycles::stored::list(context).await? {
        let label = cycle.metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default();
        changes.push(Change::cycle_label(&cycle.cycle_id, &label));
        changes.push(Change::cycle_archived(&cycle.cycle_id, cycle.archived));
        let bound = context.host.store().cycle_rows(&cycle.cycle_id)?.into_iter().map(|row| row.case_id).collect();
        for case in crate::host::cases::storage::list(context, &cycle.cycle_id, &bound).await? {
            changes.push(Change::case(&cycle.cycle_id, &case));
        }
        changes.push(Change::cycle(&cycle));
        if cycle.sealed {
            changes.push(Change::cycle_sealed(&cycle.cycle_id));
        }
    }
    record(context, changes).await
}

/// Publish This Host's Changes, Then Take Every Newer Version Other Hosts Published.
pub async fn exchange(context: &Context, transport: &Transport, own: &str, files: &[SyncFile]) -> Result<Exchanged> {
    let host = &context.host.identity().backend_id;
    let mut stored = administration::scan(context, PREFIX, None).await?.0;
    if stored.is_empty() {
        adopt(context).await?;
        stored = administration::scan(context, PREFIX, None).await?.0;
    }
    let mut local = HashMap::new();
    for object in stored {
        let entry = Entry::decode(object.payload.as_slice())?;
        context.sync.observe(entry.clock);
        local.insert(entry.key.clone(), entry);
    }
    let mut published = local.values().filter(|entry| &entry.host == host).cloned().collect::<Vec<_>>();
    published.sort_by(|left, right| left.key.cmp(&right.key));
    let ledger = Ledger { entries: published }.encode_to_vec();
    let digest = Sha256::digest(&ledger).to_vec();
    if !ledger.is_empty() && context.sync.unpublished(&digest) {
        let partial = format!("{own}{FILE}.partial");
        let mut offset = 0;
        for chunk in ledger.chunks(transport.chunk()) {
            let end = offset + chunk.len() as u64;
            transport.write(&partial, offset, chunk.to_vec(), end == ledger.len() as u64).await?;
            offset = end;
        }
        transport.rename(&partial, &format!("{own}{FILE}")).await?;
        context.sync.mark_published(digest);
    }
    let mut exchanged = Exchanged::default();
    for file in files {
        let Some((_, name)) = file.path.split_once('/').filter(|(other, _)| format!("{other}/") != own) else {
            continue;
        };
        if name != FILE || context.host.shutting_down() {
            continue;
        }
        // Archive toggles can keep the same file length and the store's timestamp can be coarse or absent.
        let bytes = fetch(transport, &file.path, file.length).await?;
        let digest = Sha256::digest(&bytes).into();
        if context.sync.seen(&file.path) == Some(digest) {
            continue;
        }
        let ledger = Ledger::decode(bytes.as_slice())?;
        let mut settled = true;
        for remote in ledger.entries {
            context.sync.observe(remote.clock);
            if local.get(&remote.key).is_some_and(|current| !remote.newer(current)) {
                continue;
            }
            match merge(context, &remote).await? {
                Applied::Waiting => settled = false,
                Applied::Stale => {}
                Applied::Done => {
                    exchanged.merged += 1;
                    context.sync.edited(&remote.key);
                    local.insert(remote.key.clone(), remote);
                }
            }
        }
        if settled {
            context.sync.mark_seen(&file.path, digest);
        }
    }
    if exchanged.merged > 0 {
        context.host.signal_change();
    }
    Ok(exchanged)
}

/* === Private Functions === */

fn now(context: &Context) -> u64 {
    u64::try_from(context.host.now_ns()).unwrap_or_default()
}

fn object_key(key: &str) -> String {
    format!("{PREFIX}{key}")
}

async fn read(context: &Context, key: &str) -> Result<(Option<Entry>, Vec<u8>)> {
    let snapshot = administration::read(context, &object_key(key), &[], None).await?;
    let entry = (!snapshot.revision.is_empty()).then(|| Entry::decode(snapshot.payload.as_slice())).transpose()?;
    Ok((entry, snapshot.revision))
}

async fn write(context: &Context, entry: &Entry, revision: Vec<u8>) -> Result<()> {
    let scope = Scope::Root(&context.host.identity().backend_id).identifier()?;
    let request_id = uuid::Uuid::now_v7().to_string();
    administration::replace(context, &object_key(&entry.key), scope, revision, &request_id, entry.encode_to_vec()).await.map(|_| ())
}

/// Read a Whole Remote Ledger File.
async fn fetch(transport: &Transport, path: &str, length: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or_default());
    while (bytes.len() as u64) < length {
        let max = u32::try_from(transport.chunk()).unwrap_or(u32::MAX);
        let chunk = transport.read(path, bytes.len() as u64, max).await?;
        if chunk.is_empty() {
            return Err(Error::Unavailable(format!("Sync: Read {path}: The Store Returned Fewer Bytes Than It Listed")));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Write Another Host's Newer Version Into the Local Record It Names.
/// Apply a Remote Entry Unless a Tester Changed the Same Field Here Since the Round Read the Ledger.
async fn merge(context: &Context, remote: &Entry) -> Result<Applied> {
    if remote.key.ends_with("/sealed") {
        // Sealing Only Ever Moves Forward, and Takes the Administration Lock Itself.
        let applied = apply(context, remote).await?;
        if matches!(applied, Applied::Done) {
            let revision = read(context, &remote.key).await?.1;
            match write(context, remote, revision).await {
                Ok(()) | Err(Error::Conflict(_)) => {}
                Err(error) => return Err(error),
            }
        }
        return Ok(applied);
    }
    // Testers' Edits Change a Record and Stamp Its Entry Under This Lock, So the Check, the Change and the Stamp Are One Step.
    let _guard = context.administration.lock().await;
    let (current, revision) = read(context, &remote.key).await?;
    if current.as_ref().is_some_and(|current| !remote.newer(current)) {
        return Ok(Applied::Stale);
    }
    let applied = apply(context, remote).await?;
    if matches!(applied, Applied::Done) {
        write(context, remote, revision).await?;
    }
    Ok(applied)
}

/// Change the Local Record an Entry Names; Every Field but a Cycle's Seal Runs Under the Caller's Administration Lock.
async fn apply(context: &Context, entry: &Entry) -> Result<Applied> {
    let parts = entry.key.split('/').collect::<Vec<_>>();
    if let ["cycle", cycle, "sealed"] = parts.as_slice() {
        // Sealing Here Freezes This Host's Own View of the Cycle Once None of Its Executions Still Runs.
        let request = CyclesSealRequest {
            name: (*cycle).into(),
            request_id: format!("sync/seal/{cycle}"),
        };
        return match crate::host::cycles::seal::handle(context, request).await {
            Ok(_) => Ok(Applied::Done),
            Err(Error::Precondition(_) | Error::NotFound(_)) => Ok(Applied::Waiting),
            Err(error) => Err(error),
        };
    }
    match parts.as_slice() {
        ["note", _] => {
            let note = OperatorNote::decode(entry.value.as_slice())?;
            let Some(cycle) = note.scope.as_ref().and_then(|scope| scope.cycle_id.as_deref()) else {
                return Ok(Applied::Done);
            };
            if crate::host::cycles::stored::get(context, cycle).await?.is_none() {
                return Ok(Applied::Waiting);
            }
            crate::host::evidence::notes::restore(context, &note).await?;
            Ok(Applied::Done)
        }
        ["cycle", cycle] => {
            if crate::host::cycles::stored::get(context, cycle).await?.is_none() && !entry.value.is_empty() {
                let shared = CycleSummary::decode(entry.value.as_slice())?;
                if shared.cycle_id != *cycle {
                    tracing::warn!(cycle, arrived = %shared.cycle_id, "Sync: Cycle Arrived Under Another Identity");
                    return Err(Error::Invalid("Sync: A Cycle Arrived Under Another Identity".into()));
                }
                let summary = CycleSummary {
                    status: dokime_protocol::host::CycleStatus::Ready as i32,
                    updated_at: shared.created_at,
                    ..shared
                };
                crate::host::cycles::stored::save(context, &summary).await?;
            }
            Ok(Applied::Done)
        }
        ["cycle", cycle, field @ ("label" | "archived")] => {
            let Some(mut summary) = crate::host::cycles::stored::get(context, cycle).await? else {
                return Ok(Applied::Waiting);
            };
            if *field == "label" {
                summary.metadata.get_or_insert_default().label = String::from_utf8_lossy(&entry.value).into_owned();
            } else {
                summary.archived = entry.value.first() == Some(&1);
            }
            crate::host::cycles::stored::save(context, &summary).await?;
            Ok(Applied::Done)
        }
        ["case", case] => {
            if entry.value.is_empty() {
                if let Some((cycle, _)) = crate::host::cases::storage::find(context, case).await? {
                    let request_id = format!("sync/case/{case}/{}", entry.clock);
                    // A Case Someone Already Ran Here Keeps Its Evidence; Only Unexecuted Cases Go.
                    match crate::host::cases::storage::delete(context, &cycle, case, &request_id).await {
                        Err(Error::Precondition(_) | Error::NotFound(_)) | Ok(_) => {}
                        Err(error) => return Err(error),
                    }
                }
                return Ok(Applied::Done);
            }
            let shared = SharedCase::decode(entry.value.as_slice())?;
            let planned = PlannedCase::decode(shared.payload.as_slice())?;
            if planned.case_id != *case {
                tracing::warn!(case, arrived = %planned.case_id, "Sync: Case Arrived Under Another Identity");
                return Err(Error::Invalid("Sync: A Case Arrived Under Another Identity".into()));
            }
            crate::host::cases::storage::adopt(context, &shared.cycle, &planned).await?;
            Ok(Applied::Done)
        }
        ["execution", execution, field @ ("label" | "archived")] => {
            let store = context.host.store();
            if matches!(store.cut(execution), Err(dokime_storage::Error::NotFound(_))) {
                return Ok(if store.deleted(execution)? { Applied::Done } else { Applied::Waiting });
            }
            if *field == "label" {
                store.set_execution_presentation(execution, Some(&String::from_utf8_lossy(&entry.value)), None)?;
            } else {
                store.set_execution_presentation(execution, None, Some(entry.value.first() == Some(&1)))?;
            }
            Ok(Applied::Done)
        }
        // A Field a Newer Dokime Shares Is Left for That Version.
        _ => Ok(Applied::Done),
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::Entry;

    fn entry(clock: u64, host: &str) -> Entry {
        Entry {
            key: "cycle/a/label".into(),
            value: Vec::new(),
            clock,
            host: host.into(),
        }
    }

    #[test]
    fn the_later_clock_wins_and_the_host_breaks_ties() {
        assert!(entry(2, "a").newer(&entry(1, "z")));
        assert!(!entry(1, "z").newer(&entry(2, "a")));
        assert!(entry(1, "b").newer(&entry(1, "a")));
        assert!(!entry(1, "a").newer(&entry(1, "a")));
    }
}
