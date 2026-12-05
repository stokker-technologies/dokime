/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Capture Operations

/* === Modules === */

pub mod copy;
mod engine;
pub mod mirror;
pub mod stop;
pub mod stream;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Third Party Imports
use tokio::sync::watch;

// Local Imports
use crate::host::Context;
use crate::host::files::sources::Sources;
use crate::{Error, Result};
use dokime_protocol::host::files::CapturesStopResponse;
use engine::Capture;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Host-Owned File Capture Bounds; Requests Carry No Limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSettings {
    /// Files One Source May Select.
    pub maximum_files: usize,
    /// Bytes One Pass Reads From One File; Streams and Follows Take the Rest on Later Passes.
    pub read_limit_bytes: u64,
    /// Streams and Mirrors Running at Once.
    pub maximum_captures: usize,
}

/// Running Streams and Mirrors, Each Owned by the Execution That Started It.
pub struct Captures {
    settings: CaptureSettings,
    sources: Arc<Sources>,
    running: Mutex<BTreeMap<u64, Running>>,
    next: AtomicU64,
}

/// One Live Capture: Its Execution, the Signal That Stops It and the Result Its Final Pass Leaves.
struct Running {
    execution: String,
    stop: watch::Sender<bool>,
    outcome: watch::Receiver<Option<CapturesStopResponse>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            maximum_files: 64,
            read_limit_bytes: 4 * 1024 * 1024,
            maximum_captures: 256,
        }
    }
}

impl Captures {
    pub fn new(settings: CaptureSettings, sources: Arc<Sources>) -> Self {
        Self {
            settings,
            sources,
            running: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
        }
    }
    /// The Host's Capture Bounds.
    pub fn settings(&self) -> &CaptureSettings {
        &self.settings
    }
    /// Stops Every Capture of an Ending Execution Before Its Evidence Closes, Then Forgets Them.
    ///
    /// Each capture takes its final pass and closes its artifacts; one nothing stopped needs no warning.
    pub async fn settle(&self, execution: &str) {
        let outcomes = self
            .lock()
            .values()
            .filter(|running| running.execution == execution)
            .map(|running| {
                running.stop.send_replace(true);
                running.outcome.clone()
            })
            .collect::<Vec<_>>();
        for mut outcome in outcomes {
            if outcome.wait_for(Option::is_some).await.is_err() {
                tracing::warn!(%execution, "Settle File Capture: Its Task Ended Without a Final Pass");
            }
        }
        self.discard(execution);
    }
    /// Forgets an Execution's Captures, Signalling Any Still Running to Stop; Used After Its Evidence Closed.
    pub fn discard(&self, execution: &str) {
        self.lock().retain(|_, running| {
            let kept = running.execution != execution;
            if !kept {
                running.stop.send_replace(true);
            }
            kept
        });
    }
    pub(crate) fn sources(&self) -> &Sources {
        &self.sources
    }
    /// Admits a Capture and Runs It as Host Work Until a Stop, the Execution's End or Shutdown.
    pub(crate) fn launch(&self, context: &Context, action: &str, capture: Capture, interval: Duration) -> Result<u64> {
        let identifier = self.next.fetch_add(1, Ordering::Relaxed);
        let (stop, stopped) = watch::channel(false);
        let (finished, outcome) = watch::channel(None);
        {
            let mut running = self.lock();
            if running.values().filter(|running| running.outcome.borrow().is_none()).count() >= self.settings.maximum_captures {
                return Err(Error::Bound(format!("{action}: Stop a Running Capture or Raise the Host's Capture Capacity")));
            }
            let execution = capture.execution().to_owned();
            running.insert(identifier, Running { execution, stop, outcome });
        }
        let work = Box::pin(async move {
            finished.send_replace(Some(capture.run(stopped, interval).await));
        });
        if let Err(error) = context.host.spawn_work(work) {
            self.lock().remove(&identifier);
            return Err(error);
        }
        Ok(identifier)
    }
    /// Stops a Capture and Returns Its Result; Every Later Stop Replays It Until the Execution Ends.
    pub(crate) async fn stop(&self, execution: &str, identifier: u64) -> Result<CapturesStopResponse> {
        let mut outcome = {
            let running = self.lock();
            let running = running
                .get(&identifier)
                .filter(|running| running.execution == execution)
                .ok_or_else(|| Error::NotFound(format!("{}: Select a Capture Started by This Execution", stop::ID)))?;
            running.stop.send_replace(true);
            running.outcome.clone()
        };
        let outcome = outcome
            .wait_for(Option::is_some)
            .await
            .map_err(|_| Error::Unavailable(format!("{}: Retry After the Host Restarts", stop::ID)))?;
        Ok(outcome.clone().unwrap_or_default())
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, Running>> {
        self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/* === Public Functions === */

/// A Live Capture's Pass Interval; Requests Name a Positive One.
pub(crate) fn interval(action: &str, interval_ms: u32) -> Result<Duration> {
    if interval_ms == 0 {
        return Err(Error::Invalid(format!("{action}: Choose a Positive Capture Interval")));
    }
    Ok(Duration::from_millis(u64::from(interval_ms)))
}

/* === Private Functions === */

/* === Tests === */
