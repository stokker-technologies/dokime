/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Sync

/* === Modules === */

mod layouts;
pub mod ledger;
mod tables;
pub mod transport;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;
use std::time::Duration;

// Third Party Imports
use harmos_operations::execution::ExecutionContext;
use harmos_operations::execution::services;
use tokio::sync::Notify;

// Local Imports
use crate::host::files::transfer::NativeReader;
use crate::native::Binding;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::backend::{SyncState, SyncStatus};
use transport::{RemoteReader, Transport};

/* === Constants === */

/// The Resident Service's Local Identity.
pub const ID: &str = "dokime.sync";

/// Where Each Host Keeps Its Sealed Executions Under Its Own Folder.
const EXECUTIONS: &str = "executions/";

/// How Often the Service Looks Again While the Host Is Still Assembling.
const ASSEMBLY_POLL: Duration = Duration::from_millis(100);

/// How Soon the Service Tries Again After Its Settings or Stores Could Not Be Read.
const RETRY: Duration = Duration::from_secs(5);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What the Sync Service Shares With the Host: Its Status, and a Wake for When Its Settings Change.
#[derive(Default)]
pub struct Shared {
    status: Mutex<SyncStatus>,
    wake: Notify,
    /// The Latest Hybrid Logical Clock This Host Issued or Saw.
    clock: Mutex<u64>,
    /// The Digest of the Ledger Last Published, and the Length and Time of Each Remote Ledger Fully Taken.
    ledgers: Mutex<Ledgers>,
    /// Executions and Cycles Testers Changed Since Their Rows Were Last Published.
    edited: Mutex<Edited>,
}

/// Rows to Publish Again; Until the First Round Publishes Them, Every Row Counts, So an Edit Made Before a Restart
/// Still Lands.
#[derive(Default)]
struct Edited {
    settled: bool,
    executions: BTreeSet<String>,
    cycles: BTreeSet<String>,
}

/// What the Service Remembers About Ledger Files Between Rounds, So Unchanged Files Are Neither Sent Nor Read Again.
#[derive(Default)]
struct Ledgers {
    published: Vec<u8>,
    seen: HashMap<String, Seen>,
}

/// A Listed File's Length and Modification Time.
type Seen = (u64, Option<(i64, i32)>);

/// The Resident Service That Shares This Host's Sealed Executions Through a Plugin's Store and Imports Everyone Else's.
///
/// Harmos stops it by dropping its running round, so it keeps no state of its own.
pub struct Service;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Shared {
    pub fn status(&self) -> SyncStatus {
        self.status.lock().map(|status| status.clone()).unwrap_or_default()
    }
    /// Run a Round Now, Such as After the Sync Settings Change.
    pub fn wake(&self) {
        self.wake.notify_one();
    }
    /// Move the Hybrid Logical Clock Past a Version Another Host or an Earlier Run Stamped.
    fn observe(&self, seen: u64) {
        let mut clock = self.clock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *clock = (*clock).max(seen);
    }

    /// The Next Stamp: Later Than Every Version Seen, Including `seen`, and No Earlier Than the Wall Clock.
    fn issue(&self, seen: u64, now: u64) -> u64 {
        let mut clock = self.clock.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        *clock = ((*clock).max(seen) + 1).max(now);
        *clock
    }

    fn unpublished(&self, digest: &[u8]) -> bool {
        self.ledgers.lock().map_or(true, |ledgers| ledgers.published != digest)
    }

    fn mark_published(&self, digest: Vec<u8>) {
        if let Ok(mut ledgers) = self.ledgers.lock() {
            ledgers.published = digest;
        }
    }

    fn seen(&self, path: &str) -> Option<Seen> {
        self.ledgers.lock().ok().and_then(|ledgers| ledgers.seen.get(path).copied())
    }

    fn mark_seen(&self, path: &str, seen: Seen) {
        if let Ok(mut ledgers) = self.ledgers.lock() {
            ledgers.seen.insert(path.into(), seen);
        }
    }

    /// Note the Row a Ledger Field Belongs To, So the Next Round Publishes It Again.
    fn edited(&self, key: &str) {
        let Ok(mut edited) = self.edited.lock() else {
            return;
        };
        match key.split('/').collect::<Vec<_>>().as_slice() {
            ["execution", execution, "label" | "archived"] => edited.executions.insert((*execution).into()),
            ["cycle", cycle] | ["cycle", cycle, "label" | "archived"] => edited.cycles.insert((*cycle).into()),
            _ => false,
        };
    }

    /// The Rows Waiting to Be Published, Leaving None Behind.
    fn take_edited(&self) -> Edited {
        let mut edited = self.edited.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::replace(&mut *edited, Edited { settled: true, ..Edited::default() })
    }

    /// Put Back Rows a Failed Round Did Not Publish.
    fn restore_edited(&self, failed: Edited) {
        let mut edited = self.edited.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        edited.settled &= failed.settled;
        edited.executions.extend(failed.executions);
        edited.cycles.extend(failed.cycles);
    }

    fn update(&self, context: &Context, change: impl FnOnce(&mut SyncStatus)) {
        if let Ok(mut status) = self.status.lock() {
            change(&mut status);
        }
        context.host.signal_change();
    }
}

impl services::Service for Service {
    type Error = Error;

    async fn initialize(_context: ExecutionContext) -> Result<Self> {
        Ok(Self)
    }

    async fn run(&mut self, execution: ExecutionContext) -> Result<()> {
        let binding = execution.resource::<Binding>().map_err(|source| Error::Unavailable(format!("Sync: {source}")))?;
        loop {
            // The Context Is Held Only for One Round, So It Never Keeps a Stopping Host Alive.
            let interval = match binding.context() {
                Some(context) => cycle(&context).await,
                None => ASSEMBLY_POLL,
            };
            let woken = binding.context().map(|context| context.sync.clone());
            let wake = async {
                match woken {
                    Some(shared) => shared.wake.notified().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = tokio::time::sleep(interval) => {}
                _ = wake => {}
            }
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// List the Stores Ready Plugins Offer, Run One Round When Sync Is On, Record the Outcome, and Return How Long to
/// Wait Before the Next.
async fn cycle(context: &Context) -> Duration {
    let read = async {
        let settings =
            crate::host::settings::preferences::read(context, None).await?.value.and_then(|value| value.sync).unwrap_or_default();
        Ok::<_, Error>((settings, transport::stores(context).await?))
    };
    let (settings, stores) = match read.await {
        Ok(read) => read,
        Err(source) => {
            context.sync.update(context, |status| failed(status, &source));
            return RETRY;
        }
    };
    let interval = Duration::from_millis(settings.interval_ms.max(1000));
    if settings.plugin.is_empty() || context.host.shutting_down() {
        context.sync.update(context, |status| {
            *status = SyncStatus {
                state: SyncState::Off as i32,
                stores,
                ..Default::default()
            }
        });
        return interval;
    }
    context.sync.update(context, |status| {
        status.state = SyncState::Syncing as i32;
        status.stores = stores;
    });
    match round(context, &settings.plugin).await {
        Ok(()) => context.sync.update(context, |status| {
            status.state = SyncState::Idle as i32;
            status.synced_at = Some(crate::host::projection::timestamp(context.host.now_ns()));
            status.failure = None;
        }),
        Err(source) => {
            tracing::warn!(%source, "Sync Round Failed");
            context.sync.update(context, |status| failed(status, &source));
        }
    }
    interval
}

fn failed(status: &mut SyncStatus, source: &Error) {
    status.state = SyncState::Failed as i32;
    status.failure = Some(source.to_string());
}

/// Share Every Sealed Execution This Host Ran That the Store Lacks, Withdraw the Ones It Deleted, Then Import
/// Every Other Host's Execution This Host Lacks. Each Execution Moved Counts as It Lands.
///
/// Imports wait while an execution runs here: an import writes as fast as storage admits, and live telemetry must
/// never queue behind it. Later rounds bring what this one left.
async fn round(context: &Context, plugin: &str) -> Result<()> {
    let transport = Transport::select(context, plugin).await?;
    let own = format!("{}/", context.host.identity().backend_id);
    let files = transport.list("").await?;
    let store = context.host.store();
    let shared = files.iter().filter_map(|file| file.path.strip_prefix(&own).and_then(archived)).map(str::to_owned).collect::<HashSet<_>>();
    for (execution, imported) in store.sealed_executions()? {
        if imported || shared.contains(&execution) || context.host.shutting_down() {
            continue;
        }
        push(context, &transport, &own, &execution).await?;
        context.sync.update(context, |status| status.pushed += 1);
    }
    for execution in &shared {
        if store.deleted(execution)? {
            transport.delete(&format!("{own}{EXECUTIONS}{execution}.zip")).await?;
        }
    }
    for file in &files {
        let Some(execution) = file.path.split_once('/').filter(|(host, _)| format!("{host}/") != own).and_then(|(_, path)| archived(path))
        else {
            continue;
        };
        if context.host.running() {
            break;
        }
        if context.host.shutting_down()
            || store.deleted(execution)?
            || !matches!(store.cut(execution), Err(dokime_storage::Error::NotFound(_)))
        {
            continue;
        }
        let reader = RemoteReader::new(transport.clone(), file.path.clone(), file.length);
        let request_id = format!("sync/{execution}/{}", uuid::Uuid::now_v7());
        crate::host::executions::import::import_from(context, reader, &request_id).await?;
        context.sync.update(context, |status| status.pulled += 1);
    }
    // Records Come After Executions, So a Label Set on an Execution Just Imported Lands on It This Round.
    ledger::exchange(context, &transport, &own, &files).await?;
    let edited = context.sync.take_edited();
    if let Err(error) = republish(context, &transport, &edited).await {
        context.sync.restore_edited(edited);
        return Err(error);
    }
    Ok(())
}

/// Publish Again the Rows of This Host's Own Executions, and of Cycles, That Testers Changed Since They Were Sealed.
/// Another Host's Execution Is Left to the Host That Ran It, Which Takes the Same Edit Through the Ledger.
async fn republish(context: &Context, transport: &Transport, edited: &Edited) -> Result<()> {
    let own = context.host.store().sealed_executions()?.into_iter().filter(|(_, imported)| !imported).map(|(execution, _)| execution);
    let (executions, cycles) = if edited.settled {
        let executions = own.filter(|execution| edited.executions.contains(execution)).collect::<Vec<_>>();
        (executions, edited.cycles.iter().cloned().collect::<Vec<_>>())
    } else {
        let cycles = crate::host::cycles::stored::list(context).await?.into_iter().map(|cycle| cycle.cycle_id).collect();
        (own.collect(), cycles)
    };
    if executions.is_empty() && cycles.is_empty() {
        return Ok(());
    }
    tables::republish(context, transport, &executions, &cycles).await
}

/// The Execution an Archive Path Under a Host's Folder Names, When It Is One.
fn archived(path: &str) -> Option<&str> {
    let execution = path.strip_prefix(EXECUTIONS)?.strip_suffix(".zip")?;
    uuid::Uuid::parse_str(execution).is_ok().then_some(execution)
}

/// Stream the Execution's Retained Archive Into the Store Under a Partial Name, Then Reveal It Whole.
async fn push(context: &Context, transport: &Transport, own: &str, execution: &str) -> Result<()> {
    let file = crate::host::evidence::archive::freeze(context, execution).await?;
    let length = file.length;
    let mut reader = NativeReader::new(context, file, None)?;
    let partial = format!("{own}{EXECUTIONS}{execution}.zip.partial");
    let mut buffer = vec![0; transport.chunk()];
    let mut offset = 0;
    loop {
        let filled = fill(&mut reader, &mut buffer)?;
        let finish = offset + filled as u64 >= length || filled == 0;
        transport.write(&partial, offset, buffer[..filled].to_vec(), finish).await?;
        offset += filled as u64;
        if finish {
            break;
        }
    }
    // Tables Before the Archive Appears, So a Failed Publication Is Retried With the Push Next Round.
    tables::publish(context, transport, execution).await?;
    transport.rename(&partial, &format!("{own}{EXECUTIONS}{execution}.zip")).await
}

/// Read Until the Buffer Is Full or the Source Ends.
fn fill(reader: &mut impl std::io::Read, buffer: &mut [u8]) -> Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]).map_err(|source| Error::Unavailable(format!("Sync: Read the Archive: {source}")))? {
            0 => break,
            read => filled += read,
        }
    }
    Ok(filled)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::archived;

    #[test]
    fn only_execution_archives_under_the_executions_folder_are_synced() {
        let execution = "01937f6e-8c1a-7d2e-9b3f-0a1b2c3d4e5f";
        assert_eq!(archived(&format!("executions/{execution}.zip")), Some(execution));
        assert_eq!(archived(&format!("executions/{execution}.zip.partial")), None);
        assert_eq!(archived("executions/../secrets.zip"), None);
        assert_eq!(archived(&format!("reports/{execution}.zip")), None);
    }
}
