/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Desktop's Own Read Load for the Whole Run: Every Plot Watched and Consumed, and the Sidebar Read Over and Over

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Third Party Imports
use tokio::task::JoinSet;
use tokio::time;
use tonic::Code;
use tonic::transport::Channel;

// Local Imports
use super::{READ_TIMEOUT, Result};
use dokime_client_internal::{
    Client, ContentArtifactsListOptions, CycleFilter, CycleOrder, CycleOrderKey, CycleSelection, CyclesListOptions, DocumentScope,
    DocumentsGetOptions,
};
use dokime_protocol::host::plots::snapshots_client::SnapshotsClient;
use dokime_protocol::host::plots::{PlotRequest, PlotStreamKind, SnapshotsWatchRequest};
use dokime_protocol::model::ArtifactScope;
use harmos_protocol::model::PageRequest;

/* === Constants === */

/// One Watch's Plots, as `WATCH_PLOTS` in crates/dokime-gui/src/plots/live-data.svelte.ts Bounds Them.
const WATCH_PLOTS: usize = 8;
/// The Desktop's Watch Reopen Back-Off.
const REOPEN_INITIAL: Duration = Duration::from_secs(1);
const REOPEN_MAX: Duration = Duration::from_secs(10);
/// Between Sidebar Rounds, So the Poller Reads Like a Busy Operator Rather Than a Spin Loop.
const SIDEBAR_PAUSE: Duration = Duration::from_secs(1);
/// The Desktop's Page Size.
const PAGE_ITEMS: u32 = 1000;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What the Load Saw: Each Read's Latency by Label, and Each Failure by Named Reason.
#[derive(Default)]
pub struct Observed {
    /// Label, Seconds Into the Run and Milliseconds; NaN When the Read Failed or Timed Out.
    pub latencies: Vec<(String, f64, f64)>,
    pub failures: BTreeMap<String, Failure>,
}

pub struct Failure {
    pub count: u64,
    pub first_s: f64,
    pub detail: String,
}

/// The Shared Record Every Load Task Writes, Timed From the Run's Start.
#[derive(Clone)]
pub struct Recorder {
    started: Instant,
    observed: Arc<Mutex<Observed>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Recorder {
    pub fn new(started: Instant) -> Self {
        Self { started, observed: Arc::default() }
    }

    pub fn latency(&self, label: &str, ms: f64) {
        let at = self.started.elapsed().as_secs_f64();
        self.observed.lock().expect("soak record lock").latencies.push((label.to_owned(), at, ms));
    }

    /// Count a Named Failure, Keeping the First Detail So the Summary Says What Happened.
    pub fn fail(&self, reason: &str, detail: impl Into<String>) {
        let at = self.started.elapsed().as_secs_f64();
        let mut observed = self.observed.lock().expect("soak record lock");
        let detail = detail.into();
        observed.failures.entry(reason.to_owned()).and_modify(|failure| failure.count += 1).or_insert_with(|| Failure {
            count: 1,
            first_s: at,
            detail,
        });
    }

    pub fn latencies(&self) -> Vec<(String, f64, f64)> {
        self.observed.lock().expect("soak record lock").latencies.clone()
    }

    pub fn take(&self) -> Observed {
        std::mem::take(&mut *self.observed.lock().expect("soak record lock"))
    }
}

/* === Public Functions === */

/// Start the Live Page's Load: One Consuming Watch per Plot Group and the Sidebar Poller, Until the Set Is Dropped.
pub fn start(
    client: &Client, snapshots: &SnapshotsClient<Channel>, scope: &DocumentScope, live: &[PlotRequest], recorder: &Recorder,
) -> JoinSet<()> {
    let mut tasks = JoinSet::new();
    for group in groups(live) {
        tasks.spawn(watch(snapshots.clone(), group, recorder.clone()));
    }
    tasks.spawn(sidebar(client.clone(), scope.clone(), recorder.clone()));
    tasks
}

/// Run a Read Under the Desktop's Client Timeout, Recording Its Latency, or NaN and a Named Failure.
pub async fn timed<T>(recorder: &Recorder, label: &str, reason: &str, future: impl Future<Output = Result<T>>) -> Option<T> {
    let started = Instant::now();
    let outcome = time::timeout(READ_TIMEOUT, future).await;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    match outcome {
        Ok(Ok(value)) => {
            recorder.latency(label, ms);
            Some(value)
        }
        Ok(Err(error)) => {
            recorder.latency(label, f64::NAN);
            recorder.fail(&format!("{reason} Failed"), format!("{label}: {error}"));
            None
        }
        Err(_) => {
            recorder.latency(label, f64::NAN);
            recorder.fail(&format!("{reason} Timeout"), format!("{label} Exceeded {READ_TIMEOUT:?}"));
            None
        }
    }
}

/* === Private Functions === */

/// Consecutive Plots of One Kind, at Most `WATCH_PLOTS` Each, as the Desktop Groups Its Watches.
fn groups(requests: &[PlotRequest]) -> Vec<Vec<PlotRequest>> {
    let mut groups: Vec<Vec<PlotRequest>> = Vec::new();
    for request in requests {
        match groups.last_mut() {
            Some(group) if group.len() < WATCH_PLOTS && group[0].plot_type == request.plot_type => group.push(request.clone()),
            _ => groups.push(vec![request.clone()]),
        }
    }
    groups
}

/// Keep One Group's Watch Open and Consumed; Each Revision's Wait Is a Refresh, and a Silent Watch Counts as a Stall.
async fn watch(mut snapshots: SnapshotsClient<Channel>, requests: Vec<PlotRequest>, recorder: Recorder) {
    let label =
        format!("Watch {}", requests.iter().map(|request| request.plot_id.clone().unwrap_or_default()).collect::<Vec<_>>().join("+"));
    let mut delay = REOPEN_INITIAL;
    loop {
        let request = SnapshotsWatchRequest {
            requests: requests.clone(),
            ..Default::default()
        };
        let mut stream = match snapshots.watch(request).await {
            Ok(response) => response.into_inner(),
            Err(error) => {
                recorder.fail("Plot Watch Failed", format!("{label}: {error}"));
                time::sleep(delay).await;
                delay = (delay * 2).min(REOPEN_MAX);
                continue;
            }
        };
        let mut last = Instant::now();
        let resync = loop {
            match time::timeout(READ_TIMEOUT, stream.message()).await {
                // A Silent Watch Records Its Wait So Far, Then Keeps Waiting From the Same Revision.
                Err(_) => {
                    recorder.latency(&label, last.elapsed().as_secs_f64() * 1000.0);
                    recorder.fail("Plot Refresh Stall", format!("{label}: No Revision Within {READ_TIMEOUT:?}"));
                }
                Ok(Ok(Some(message))) => {
                    if message.resync_required.is_some() {
                        break true;
                    }
                    recorder.latency(&label, last.elapsed().as_secs_f64() * 1000.0);
                    last = Instant::now();
                    delay = REOPEN_INITIAL;
                    for update in message.updates.iter().filter(|update| update.kind == PlotStreamKind::Error as i32) {
                        let envelope = update.envelope.as_ref();
                        let plot = envelope.map(|envelope| envelope.plot_id.as_str()).unwrap_or_default();
                        let warnings = envelope.map(|envelope| envelope.warnings.join("; ")).unwrap_or_default();
                        recorder.fail("Plot Refresh Error", format!("{plot}: {warnings}"));
                    }
                }
                Ok(Ok(None)) => break false,
                // The Host Ends Every Watch at Its Deadline and Asks for a Reopen, as the Desktop Does at Once.
                Ok(Err(error)) if error.code() == Code::DeadlineExceeded && error.message().ends_with("Reopen After Its Deadline") => {
                    break true;
                }
                Ok(Err(error)) => {
                    recorder.fail("Plot Watch Failed", format!("{label}: {error}"));
                    break false;
                }
            }
        };
        // A Resync Reopens at Once; Any Other End Backs Off as the Desktop Does.
        if !resync {
            time::sleep(delay).await;
            delay = (delay * 2).min(REOPEN_MAX);
        }
    }
}

/// The Sidebar's Reads Round After Round: the Cycle's Cases, Every Cycle, the Execution's Document and Its Artifacts.
async fn sidebar(client: Client, scope: DocumentScope, recorder: Recorder) {
    let reason = "Sidebar Read";
    loop {
        timed(&recorder, "Cases/List", reason, async { Ok(client.cases.list(scope.cycle_id.clone()).await?) }).await;
        timed(&recorder, "Cycles/List", reason, cycles(&client)).await;
        timed(&recorder, "Documents/Get", reason, document(&client, &scope)).await;
        timed(&recorder, "Artifacts/List", reason, artifacts(&client, &scope.execution_id)).await;
        time::sleep(SIDEBAR_PAUSE).await;
    }
}

/// Every Page of Cycles, Newest First, as the Desktop Lists Them.
async fn cycles(client: &Client) -> Result<usize> {
    let order = CycleOrder {
        key: CycleOrderKey::UpdatedAt as i32,
        descending: true,
    };
    let mut options = CyclesListOptions {
        page: Some(page_request(String::new())),
        ..Default::default()
    };
    let mut count = 0;
    loop {
        let page = client.cycles.list_with(CycleSelection::default(), CycleFilter::default(), order, options.clone()).await?;
        count += page.cycles.len();
        if page.next_page_token.is_empty() {
            return Ok(count);
        }
        options.page = Some(page_request(page.next_page_token));
        options.at = page.resolved_at;
    }
}

/// Every Page of the Execution's Document.
pub async fn document(client: &Client, scope: &DocumentScope) -> Result<u64> {
    let (mut frames, mut options) = (0, DocumentsGetOptions::default());
    loop {
        let page = client.documents.get_with(scope.clone(), "", options.clone()).await?;
        frames += page.frames.len() as u64;
        if page.next_page_token.is_empty() {
            return Ok(frames);
        }
        options.page_token = Some(page.next_page_token);
        options.at = page.resolved_at;
    }
}

/// Every Artifact the Execution Holds, Growing Ones at Their Live Size.
pub async fn artifacts(client: &Client, execution: &str) -> Result<Vec<dokime_protocol::model::ArtifactMetadata>> {
    let scope = ArtifactScope {
        execution_id: Some(execution.into()),
        ..Default::default()
    };
    let mut options = ContentArtifactsListOptions {
        page: Some(page_request(String::new())),
        ..Default::default()
    };
    let mut artifacts = Vec::new();
    loop {
        let page = client.content.artifacts.list_with(scope.clone(), options.clone()).await?;
        artifacts.extend(page.artifacts);
        if page.next_page_token.is_empty() {
            return Ok(artifacts);
        }
        options.page = Some(page_request(page.next_page_token));
        options.at = page.resolved_at;
    }
}

fn page_request(page_token: String) -> PageRequest {
    PageRequest {
        page_size: PAGE_ITEMS,
        max_bytes: 3_145_728,
        page_token,
    }
}

/* === Tests === */
