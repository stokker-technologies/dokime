/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Managed Plugin Revival
//
// Harmos leaves a managed plugin whose process died Unavailable until someone restarts it. The host restarts an
// enabled managed entry that failed this way, backing off while it keeps failing, so a crash mid-run costs the
// streams a few seconds instead of every capture until an operator notices.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::time::Duration;

// Third Party Imports
use harmos_operations::plugins::Restart;
use harmos_protocol::host::{PluginEntry, PluginState, PluginsRestartRequest, plugin_placement};
use harmos_runtime::operations::OperationManager;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

// Local Imports

/* === Constants === */

/// The First Restart Waits This Long; Each Failed Restart Doubles It Up to `LONGEST_BACKOFF`.
const FIRST_BACKOFF: Duration = Duration::from_secs(1);

const LONGEST_BACKOFF: Duration = Duration::from_secs(60);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Pending Restarts and Consecutive Failures per Entry Name.
#[derive(Default)]
pub(super) struct Revival {
    failures: BTreeMap<String, u32>,
    pending: BTreeMap<String, JoinHandle<()>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Revival {
    /// Schedule a Restart for an Entry That Died, or Forget One That Recovered, Stopped or Was Deleted.
    pub(super) fn observe(&mut self, entry: &PluginEntry, operations: &OperationManager, cancellation: &CancellationToken) {
        self.pending.retain(|_, task| !task.is_finished());
        // A Restart Passes Through Connecting, Which Keeps the Failure Count Until the Entry Is Ready Again.
        if !revivable(entry) {
            if entry.state != PluginState::Connecting as i32 {
                self.forget(&entry.name);
            }
            return;
        }
        if self.pending.contains_key(&entry.name) {
            return;
        }
        let failures = self.failures.entry(entry.name.clone()).or_default();
        let delay = backoff(*failures);
        *failures = failures.saturating_add(1);
        let failure = entry.failure.as_ref().map(|failure| failure.message.clone()).unwrap_or_default();
        tracing::warn!(plugin = %entry.name, %failure, delay_ms = delay.as_millis() as u64, "Plugin Became Unavailable; Restarting It");
        let request = PluginsRestartRequest {
            name: entry.name.clone(),
            expected_revision: entry.revision.clone(),
        };
        let operations = operations.clone();
        let cancellation = cancellation.clone();
        let task = tokio::spawn(async move {
            tokio::select! {
                biased;
                () = cancellation.cancelled() => return,
                () = tokio::time::sleep(delay) => {}
            }
            let name = request.name.clone();
            if let Err(error) = operations.call_protobuf::<Restart>(request).await {
                tracing::warn!(plugin = %name, %error, "Restart Unavailable Plugin: Retrying on Its Next Failure");
            }
        });
        self.pending.insert(entry.name.clone(), task);
    }

    /// Drop an Entry's History and Any Restart Still Waiting.
    pub(super) fn forget(&mut self, name: &str) {
        self.failures.remove(name);
        if let Some(task) = self.pending.remove(name) {
            task.abort();
        }
    }
}

impl Drop for Revival {
    fn drop(&mut self) {
        for task in self.pending.values() {
            task.abort();
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// An Enabled Managed Entry the Library Reports Unavailable With a Failure.
fn revivable(entry: &PluginEntry) -> bool {
    let managed =
        matches!(entry.placement.as_ref().and_then(|placement| placement.kind.as_ref()), Some(plugin_placement::Kind::Managed(_)));
    let enabled = entry.value.as_ref().is_some_and(|value| value.enabled);
    managed && enabled && entry.state == PluginState::Unavailable as i32 && entry.failure.is_some()
}

fn backoff(failures: u32) -> Duration {
    FIRST_BACKOFF.saturating_mul(2u32.saturating_pow(failures)).min(LONGEST_BACKOFF)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use harmos_protocol::host::{PluginManaged, PluginPlacement, PluginValue};
    use harmos_protocol::model::Failure;

    use super::*;

    fn entry(state: PluginState, enabled: bool, managed: bool) -> PluginEntry {
        let kind = if managed {
            plugin_placement::Kind::Managed(PluginManaged::default())
        } else {
            plugin_placement::Kind::Remote(Default::default())
        };
        PluginEntry {
            name: "host".into(),
            placement: Some(PluginPlacement { kind: Some(kind) }),
            value: Some(PluginValue { enabled }),
            state: state as i32,
            failure: (state == PluginState::Unavailable).then(|| Failure {
                message: "plugin connection closed".into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn only_an_enabled_managed_entry_that_died_is_revived() {
        assert!(revivable(&entry(PluginState::Unavailable, true, true)));
        assert!(!revivable(&entry(PluginState::Unavailable, false, true)), "Leave a Disabled Entry Stopped");
        assert!(!revivable(&entry(PluginState::Unavailable, true, false)), "Remote Entries Reconnect Themselves");
        assert!(!revivable(&entry(PluginState::Ready, true, true)));
        assert!(!revivable(&entry(PluginState::Stopped, true, true)));
    }

    #[test]
    fn restarts_back_off_while_the_plugin_keeps_failing() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(3), Duration::from_secs(8));
        assert_eq!(backoff(40), LONGEST_BACKOFF);
    }
}
