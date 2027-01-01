/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};
use std::error;
use std::sync::{Arc, Weak, atomic::AtomicU32};

// Third Party Imports
use harmos_protocol::host::PluginEntry;
use harmos_protocol::model::Declarations;
use harmos_runtime::operations::OperationHost;
use harmos_runtime::plugin::grpc::{self, ObserverReport, ScopedBinding, TrailingGap};
use prost::Message;
use prost_types::Timestamp;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::oneshot::{self, Receiver};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

// Local Imports
use crate::{
    Error, Result,
    capabilities::can_start,
    clock,
    dispatch::Dispatch,
    execution_manager::{Active, ExecutionManager},
    host::lock,
    run_control::RunControl,
    streams::{ExecutionTime, SampleScope, StreamGap, gap_evidence},
};
use harmos_protocol::model::{Classification, Failure};

use dokime_operations::Resources;
use dokime_operations::host::Context;
use dokime_operations::host::evidence::notes;
use dokime_operations::host::evidence::samples::append::Writers;
use dokime_operations::host::executions::streams::Streams;
use dokime_operations::host::reports;
use dokime_protocol::host::evidence::{LogsAppendRequest, NoteWritable, NotesCreateRequest};
use dokime_protocol::host::execution_outcome::Attribution;
use dokime_protocol::host::executions::{ExecutionCommandPhase, ExecutionCommandReceipt};
use dokime_protocol::host::{EvaluatedOutcome, ExecutionMode, ExecutionOutcome, ResultStatus, UnevaluatedOutcome};
use dokime_protocol::model::origin;
use dokime_protocol::model::{Origin, Severity, Suites, Termination};
use dokime_protocol::plugin::{
    CriteriaEvaluateRequest, CriteriaEvaluateResponse, ExecutionsCleanupRequest, ExecutionsCleanupResponse, ExecutionsInitializeRequest,
    ExecutionsInitializeResponse, StepsExecuteRequest, StepsExecuteResponse,
};
use dokime_storage::{ExecutionSnapshot, ExecutionState, OutcomeCounts, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Cycle {
    pub identifier: String,
    pub executions: Vec<String>,
    store: Store,
    result: Receiver<Result<Completed>>,
}

/// What a Sealed Cycle Task Reports; Evidence Is Read Only When a Caller Waits for It.
struct Completed {
    executions: Vec<String>,
    states: Vec<RunState>,
    counts: OutcomeCounts,
}

#[derive(Debug)]
pub struct CycleResult {
    pub executions: Vec<ExecutionSnapshot>,
    pub states: Vec<RunState>,
    pub counts: OutcomeCounts,
}
struct ActiveRun {
    bindings: Vec<(ScopedBinding, Vec<String>)>,
    release: Option<Arc<Release>>,
}
/// Whether the Run's Sample Demand Is Open in Every Owner's Binding.
#[derive(Default)]
struct Demand {
    /// The Plugin Registered Its Unit, So the Host May Grant Stream Windows; Pauses Before That Are Left to This Grant.
    granted: bool,
    opened: bool,
    /// The Pause State the Demand Last Followed, So a Resume Reopens It Whenever the Pause Arrived.
    held: bool,
    /// Evaluation Has Begun, So Nothing Reopens the Demand.
    ended: bool,
}
// Releases the Run's Scope, Failures and Prompts When Dropped.
struct Release {
    host: ExecutionManager,
    execution: String,
}

/* === Enums === */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunState {
    Queued,
    Initializing,
    Stepping,
    Evaluating,
    CleaningUp,
    Sealed,
}

/* === Traits === */

/* === Implementations === */

impl Cycle {
    /// Await the Cycle and Read Each Execution's Sealed Evidence, Including Every Sample.
    ///
    /// The run itself never materializes its samples; only this caller-requested read does.
    pub async fn wait(self) -> Result<CycleResult> {
        let completed = self.result.await.map_err(|_| Error::Invalid("Wait for Cycle: Inspect the Failed Execution Task".into()))??;
        let executions = completed.executions.iter().map(|execution| Ok(self.store.read(execution)?)).collect::<Result<Vec<_>>>()?;
        Ok(CycleResult {
            executions,
            states: completed.states,
            counts: completed.counts,
        })
    }
}
impl ActiveRun {
    // Stop Scoped Calls and Await Accepted Ingestion, Every Owner's Binding at Once; the Scope Stays Until Drop.
    //
    // Each close is its own task holding the release, so a dropped close still drains before the scope is released.
    async fn close(&mut self) -> Result<()> {
        let closing = self
            .bindings
            .drain(..)
            .map(|(binding, _)| {
                let release = self.release.clone();
                tokio::spawn(async move {
                    let closed = binding.close().await;
                    drop(release);
                    closed
                })
            })
            .collect::<Vec<_>>();
        let mut failure = None;
        for closed in closing {
            match closed.await {
                Ok(Ok(())) => {}
                Ok(Err(source)) => {
                    failure.get_or_insert_with(|| settlement("Close Execution Binding", &source));
                }
                Err(error) => {
                    failure.get_or_insert(Error::Join(error));
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
impl Demand {
    /// Match the Pause State: Close While Paused, Otherwise Open, Once the Plugin Registered Its Unit and Until Evaluation.
    async fn follow(&mut self, paused: bool, bindings: &[(ScopedBinding, Vec<String>)]) -> Result<()> {
        self.held = paused;
        if self.ended || !self.granted {
            return Ok(());
        }
        if paused {
            self.close(bindings).await
        } else if self.opened {
            Ok(())
        } else {
            self.open(bindings).await
        }
    }
    async fn open(&mut self, bindings: &[(ScopedBinding, Vec<String>)]) -> Result<()> {
        // A Partly Opened Demand Is Still Closed by the Run's Cleanup.
        self.opened = true;
        for (binding, streams) in bindings {
            binding.start_samples(streams).await.map_err(|source| samples_settlement("Start Execution Samples", &source, streams))?;
        }
        Ok(())
    }
    async fn close(&mut self, bindings: &[(ScopedBinding, Vec<String>)]) -> Result<()> {
        if !std::mem::take(&mut self.opened) {
            return Ok(());
        }
        let mut failure = None;
        for (binding, streams) in bindings {
            if let Err(source) = binding.stop_samples().await {
                failure.get_or_insert_with(|| samples_settlement("Stop Execution Samples", &source, streams));
            }
        }
        failure.map_or(Ok(()), Err)
    }
}
impl Drop for ActiveRun {
    fn drop(&mut self) {
        // A Panic or Dropped Run Hands Its Binding to a Host Task That Drains Before Release.
        // A Task That Never Runs Still Drops Both, Which Signals Close and Releases.
        let Some(release) = self.release.take() else { return };
        if self.bindings.is_empty() {
            return;
        }
        let bindings = std::mem::take(&mut self.bindings);
        let host = release.host.clone();
        let _ = host.spawn(async move {
            for (binding, _) in bindings {
                if let Err(source) = binding.close().await {
                    let source = settlement("Close Abandoned Execution Binding", &source);
                    let execution = &release.execution;
                    tracing::error!(%execution, %source, "Close Abandoned Execution Binding; Inspect the Interrupted Evidence");
                }
            }
            drop(release);
        });
    }
}
impl Drop for Release {
    fn drop(&mut self) {
        let (host, execution) = (&self.host, self.execution.as_str());
        if let Ok(mut active) = host.inner.active.lock() {
            active.remove(execution);
        }
        if let Ok(mut scopes) = host.inner.sample_scopes.lock() {
            scopes.remove(execution);
        }
        if let Ok(mut failures) = host.inner.sample_failures.lock() {
            failures.remove(execution);
        }
        host.inner.prompts.clear(execution);
        host.signal_change();
    }
}

/* === Public Functions === */

/// Launch Unstarted Executions of One Cycle Together; Each Is Checked Before Any Starts.
pub(crate) async fn start_existing_mode(
    host: ExecutionManager, executions: &[String], mode: ExecutionMode, operator: &str,
) -> Result<Cycle> {
    let operator = dokime_operations::host::executions::create::operator(operator)?;
    let context = host.context("Start Execution")?;
    let mut cycle: Option<String> = None;
    let mut prepared = Vec::with_capacity(executions.len());
    for execution in executions {
        let cut = host.inner.store.cut(execution)?;
        if cycle.as_ref().is_some_and(|cycle| *cycle != cut.execution.cycle) {
            return Err(Error::Invalid("Start Executions: Select Executions of One Cycle".into()));
        }
        if let Some(cycle) = dokime_operations::host::cycles::stored::get(&context, &cut.execution.cycle).await?
            && cycle.sealed
        {
            return Err(Error::Invalid("Start Execution: Its Cycle Is Sealed; Create a New Cycle".into()));
        }
        if !can_start(&cut, host.is_active(execution)?) {
            return Err(Error::Invalid(
                "Start Execution: Select Unstarted Open PluginRun Evidence; Rerun Sealed Evidence Separately".into(),
            ));
        }
        let origin = cut.execution.origin.ok_or_else(|| Error::Invalid("Start Execution: Supply a PluginRun Origin".into()))?;
        let Some(origin::Kind::PluginRun(run)) = origin.kind.as_ref() else {
            return Err(Error::Invalid("Start Execution: Imports Cannot Enter the Run Queue".into()));
        };
        run.validate().map_err(Error::Invalid)?;
        let entry = host.entry(&run.plugin).await?;
        if entry.description.as_ref().unwrap().declarations.as_ref().is_none_or(|catalog| catalog.digest != run.digest)
            || entry.description.as_ref().unwrap().started_at != run.started_at
        {
            return Err(Error::Invalid("Start Execution: Rematerialize the Changed Plugin Catalog into New Execution Evidence".into()));
        }
        host.streams(&entry, &run.test_case.as_ref().unwrap().streams).await?;
        cycle = Some(cut.execution.cycle);
        prepared.push((execution.clone(), origin, entry));
    }
    let cycle = cycle.ok_or_else(|| Error::Invalid("Start Executions: Select at Least One Execution".into()))?;
    host.register_cycle(&cycle).await?;
    // Admission serializes starts. Keep the active map available to readers during storage writes.
    for execution in executions {
        let cut = host.inner.store.cut(execution)?;
        if !can_start(&cut, host.is_active(execution)?) {
            return Err(Error::Invalid(
                "Start Execution: Reload Controls and Select Unstarted Open PluginRun Evidence Without an Active Run".into(),
            ));
        }
        if cut.execution.operator != operator {
            host.inner.store.record_operator(execution, &operator)?;
        }
    }
    {
        let mut active = lock(&host.inner.active)?;
        for (execution, origin, _) in &prepared {
            let Some(origin::Kind::PluginRun(run)) = origin.kind.as_ref() else { unreachable!() };
            active.insert(
                execution.clone(),
                Active {
                    plugin: run.plugin.clone(),
                    control: Arc::new(if mode == ExecutionMode::Interactive { RunControl::interactive() } else { RunControl::default() }),
                },
            );
        }
    }
    launch(host, cycle, executions.to_vec(), prepared)
}

/* === Private Functions === */

/// Name the Binding Action That Failed and What Resolves It.
fn settlement(action: &str, source: &grpc::Error) -> Error {
    if let Some(error) = stream_failure(action, source) {
        return error;
    }
    match source {
        grpc::Error::Deadline { .. } => Error::Invalid(format!(
            "{action}: The Plugin Did Not Settle Its Samples Within stop_grace; Rebuild It on an SDK That Ends Samples When the Host \
             Closes Demand, Then Rerun the Execution"
        )),
        source => Error::Invalid(format!("{action}: {source}")),
    }
}

/// Name the Execution's Streams and the Action When Their Samples Could Not Settle.
fn samples_settlement(action: &str, source: &grpc::Error, streams: &[String]) -> Error {
    if matches!(source, grpc::Error::Deadline { .. }) {
        return settlement(action, source);
    }
    if let Some(error) = stream_failure(action, source) {
        return error;
    }
    // The Library Wraps a Failed Window Answer; Its Causes Say Why the Window Failed.
    let streams = streams.join(", ");
    Error::Invalid(format!("{action}: Streams {streams}: {}; Rerun the Execution", harmos_runtime::failure::Report(source)))
}

/// Name the Stream or Plugin That Failed and the Host or Plugin Setting or Change That Resolves It.
///
/// The library reports a stream that fell behind its window end, a publication pool full of rows
/// storage has not taken in, a window too large for that pool, a window the plugin failed, and a
/// plugin that did not load within its deadline, possibly beneath other causes.
fn stream_failure(action: &str, source: &(dyn error::Error + 'static)) -> Option<Error> {
    const WINDOW: &str = "Shorten Its Window (the Observer's Window Setting or interval_window_ms)";
    let mut cause: Option<&(dyn error::Error + 'static)> = Some(source);
    while let Some(current) = cause {
        let message = match current.downcast_ref::<grpc::Error>() {
            Some(grpc::Error::Lagging { stream, lag, limit, consecutive_windows }) => Some(format!(
                "{action}: Stream {stream} Fell {lag:?} Behind Its Window End, Past Its Lag Limit of {limit:?} for \
                 {consecutive_windows} Consecutive Windows; Lower Its Rate or the \
                 Number of Streams, {WINDOW} or Raise interval_lag_windows, Then Rerun the Execution"
            )),
            Some(grpc::Error::PoolFull { stream, bytes, rows }) => Some(format!(
                "{action}: Stream {stream} Found the Shared Plugin Publication Pool ({bytes} Bytes, {rows} Rows) Full of Rows Storage \
                 Has Not Taken In; Lower Its Rate or the Number of Streams, or {WINDOW}, Then Rerun the Execution"
            )),
            Some(grpc::Error::WindowExceedsPool { stream, samples, needed, bytes, rows }) => Some(format!(
                "{action}: Stream {stream} Needs at Least {needed} Bytes for One Window of {samples} Samples, More Than the Shared \
                 Plugin Publication Pool Holds ({bytes} Bytes, {rows} Rows); {WINDOW} or Lower Its Rate, Then Rerun the Execution"
            )),
            Some(grpc::Error::WindowFailed { stream, status, message }) => Some(format!(
                "{action}: The Plugin Failed a Window of Stream {stream} ({status:?}: {message}); Correct the Plugin's Sampling of \
                 That Stream, Then Rerun the Execution"
            )),
            Some(grpc::Error::LoadDeadline { plugin, timeout, .. }) => {
                tracing::warn!(%plugin, ?timeout, "Plugin Did Not Load in Time");
                Some(format!(
                    "{action}: Its Plugin Did Not Load Within {timeout:?}, the Plugins Operation Timeout; Check Its Startup Logs and \
                     Make It Start Faster, Then Rerun the Execution"
                ))
            }
            _ => None,
        };
        if let Some(message) = message {
            return Some(Error::Invalid(message));
        }
        cause = current.source();
    }
    None
}

/// Note Each Observer Failure Streak on the Execution as the Observer's Plugin: Once When It Starts, Once When It Recovers.
///
/// After `stop` the reports already sent are still noted, then the task ends with the streams it noted.
async fn note_observer_reports(
    mut reports: UnboundedReceiver<ObserverReport>, context: Context, stop: CancellationToken,
) -> BTreeSet<String> {
    let mut noted = BTreeSet::new();
    for index in 0_u64.. {
        let report = tokio::select! {
            biased;
            report = reports.recv() => report,
            () = stop.cancelled() => reports.try_recv().ok(),
        };
        let Some(ObserverReport { stream, error, skipped, recovered, .. }) = report else { break };
        let message = if recovered {
            format!("Observer {stream} Recovered; Its Hole of {skipped} Samples Is Recorded as a Gap in the Stream. Cause: {error}")
        } else {
            format!(
                "Observer {stream} Failed; Its Samples Stay a Hole Until It Recovers. Check What It Samples, or Declare It Strict to \
                 Fail the Execution Instead. Cause: {error}"
            )
        };
        note(&context, format!("observer:{stream}:{index}"), message).await;
        noted.insert(stream);
    }
    noted
}

/// Warn on the Execution About the Samples Its Streams Missed, Leaving Out Those Whose Observer Failure Is Already `noted`.
///
/// A plugin that does not answer in time leaves only gaps behind, so without this note a passed execution hides them.
async fn note_missed_samples(store: &Store, context: &Context, execution: &str, noted: &BTreeSet<String>) -> Result<()> {
    let frontier = store.cut(execution)?.frontier;
    let mut missed = BTreeMap::<String, u64>::new();
    for evidence in store.evidence_of_kinds(execution, &["streams:gap"], frontier)? {
        let gap: StreamGap = serde_json::from_slice(&evidence.payload)
            .map_err(|source| Error::Invalid(format!("Note Missed Samples: Read a Stream Gap: {source}")))?;
        if !noted.contains(&gap.stream) {
            let total = missed.entry(gap.stream).or_default();
            *total = total.saturating_add(gap.missed);
        }
    }
    if missed.is_empty() {
        return Ok(());
    }
    let streams = missed.iter().map(|(stream, missed)| format!("{stream} ({missed})")).collect::<Vec<_>>().join(", ");
    let message = format!(
        "Warning: Samples Are Missing Because the Plugin or This PC Did Not Keep Up. Run Blocking Calls in a Thread, or Sample Less \
         Often. Missed Samples by Stream: {streams}"
    );
    note(context, "missed-samples".into(), message).await;
    Ok(())
}

/// Write One Bounded Note on the Calling Execution; a Refused Note Only Warns, Because the Evidence Still Records the Hole.
async fn note(context: &Context, request_id: String, mut message: String) {
    message.truncate(message.floor_char_boundary(context.settings.message_bytes / 2));
    let request = NotesCreateRequest {
        value: Some(NoteWritable { message }),
        request_id,
        ..Default::default()
    };
    if let Err(error) = notes::create::handle(context, request).await {
        tracing::warn!(%error, "Note Missing Samples: The Stream's Gap Still Records the Hole");
    }
}

fn launch(
    host: ExecutionManager, identifier: String, executions: Vec<String>, prepared: Vec<(String, Origin, PluginEntry)>,
) -> Result<Cycle> {
    host.track(&executions)?;
    let (send, result) = oneshot::channel();
    let store = host.inner.store.clone();
    let owner = host.clone();
    owner.spawn(async move {
        let mut workers = Vec::new();
        for (execution, origin, entry) in prepared {
            let host = host.clone();
            // Join Each Driver Separately So Even a Panic Settles Its Evidence Before Any Sibling Has to Finish.
            let driver = tokio::spawn(drive(host.clone(), execution.clone(), origin, entry));
            workers.push(tokio::spawn(async move {
                let result = driver.await.map_err(Error::Join).flatten();
                let settled = if result.is_err() { settle_admitted(&host, &execution).await } else { Ok(()) };
                let failure = settled.as_ref().err().or(result.as_ref().err()).map(ToString::to_string);
                host.finish_progress(&execution, failure)?;
                if let Err(error) = settled {
                    tracing::error!(%execution, %error, "Settle Execution");
                    return Err(error);
                }
                if let Some(context) = host.inner.context.get().and_then(Weak::upgrade)
                    && !context.host.shutting_down()
                    && let Err(error) = reports::create::freeze(&context, &execution).await
                {
                    tracing::warn!(%execution, %error, "Freeze Report: Download Creates It on Demand");
                }
                result
            }));
        }
        // Each Worker Has Its Own Finalization Task. Collect Their Results in Admission Order.
        let mut settled = Vec::new();
        for worker in workers {
            settled.push(worker.await);
        }
        let result = (|| {
            let mut executions = Vec::new();
            let mut outcomes = Vec::new();
            let mut states = Vec::new();
            for result in settled {
                let (execution, execution_states) = result??;
                outcomes.extend(host.inner.store.cut(&execution)?.execution.outcome);
                executions.push(execution);
                states.extend(execution_states);
            }
            let counts = OutcomeCounts::from_outcomes(outcomes.iter());
            Ok(Completed { executions, states, counts })
        })();
        let _ = send.send(result);
    })?;
    Ok(Cycle { identifier, executions, store, result })
}

/// A Command's Receipt Once Its Work Ended, With the Reason It Did Not Complete.
fn settled(
    command: ExecutionCommandReceipt, phase: ExecutionCommandPhase, failure: Option<&Error>, now_ns: i64,
) -> ExecutionCommandReceipt {
    ExecutionCommandReceipt {
        phase: phase as i32,
        detail: failure.map(ToString::to_string),
        updated_at: Some(Timestamp {
            seconds: now_ns.div_euclid(1_000_000_000),
            nanos: now_ns.rem_euclid(1_000_000_000) as i32,
        }),
        ..command
    }
}

/// Close the Sample Demand While the Run Is Paused and Reopen It on Resume; Returns Only on a Failure.
async fn follow_pauses(control: &RunControl, demand: &tokio::sync::Mutex<Demand>, bindings: &[(ScopedBinding, Vec<String>)]) -> Result<()> {
    loop {
        let held = demand.lock().await.held;
        let paused = control.pause_changed(held).await?;
        // A Stopping Run Resumes Its Clock Alone; Its Cleanup Closes the Demand.
        if control.stop_reason()?.is_some() {
            return std::future::pending().await;
        }
        demand.lock().await.follow(paused, bindings).await?;
    }
}

/// Store Every Sample Taken Until Now, So It Precedes the Next Fact of the Execution.
async fn flush(bindings: &[(ScopedBinding, Vec<String>)]) -> Result<()> {
    for (binding, streams) in bindings {
        binding.flush_samples().await.map_err(|source| samples_settlement("Flush Execution Samples", &source, streams))?;
    }
    Ok(())
}

/// Close and Seal an Admitted Execution Its Worker Left Open, Once Its Run Has Drained.
async fn settle_admitted(host: &ExecutionManager, execution: &str) -> Result<()> {
    // A Failed Worker's Binding Drains Before Its Streams Close.
    host.settled(execution).await?;
    if host.inner.store.cut(execution)?.state == ExecutionState::Open {
        host.settle_content(execution).await;
        let context = host.context("Settle Execution")?;
        let _finality = context.administration.lock().await;
        if host.inner.store.cut(execution)?.state == ExecutionState::Sealed {
            return Ok(());
        }
        host.inner.store.close_streams(execution)?;
        host.inner
            .store
            .close(
                execution,
                Termination::Interrupted,
                ExecutionOutcome {
                    attribution: Some(Attribution::NotEvaluated(UnevaluatedOutcome {
                        termination: Termination::Interrupted as i32,
                        reason: "Execution Worker Failed; Inspect the Host Diagnostic".into(),
                    })),
                },
            )
            .await?;
    }
    if host.inner.store.cut(execution)?.state == ExecutionState::Closed {
        host.inner.store.seal(execution, clock::date(host.now_ns()).into())?;
    }
    Ok(())
}

async fn drive(host: ExecutionManager, execution: String, origin: Origin, entry: PluginEntry) -> Result<(String, Vec<RunState>)> {
    let mut states = Vec::new();
    let mut active = ActiveRun {
        bindings: Vec::new(),
        release: Some(Arc::new(Release {
            host: host.clone(),
            execution: execution.clone(),
        })),
    };
    let control = lock(&host.inner.active)?.get(&execution).unwrap().control.clone();
    tracing::info!(execution = %execution, "Queued Execution");
    states.push(RunState::Queued);
    let Some(origin::Kind::PluginRun(run)) = origin.kind.as_ref() else { unreachable!() };
    let case = run.test_case.as_ref().unwrap();
    let description = entry.description.as_ref().ok_or_else(|| Error::Invalid("Start Execution: Discover the Plugin".into()))?;
    let catalog = description.declarations.as_ref().ok_or_else(|| Error::Invalid("Start Execution: Discover Its Catalog".into()))?;
    let suites = catalog
        .sections
        .iter()
        .find(|section| section.r#type == "dokime.model.v1.Suites")
        .ok_or_else(|| Error::Invalid("Start Execution: Declare Its Suites".into()))?;
    let suites = Suites::decode(suites.payload.as_slice())?;
    let template = suites
        .suites
        .iter()
        .flat_map(|suite| &suite.templates)
        .find(|template| template.metadata.as_ref().is_some_and(|metadata| metadata.identifier == run.template))
        .ok_or_else(|| Error::Invalid("Start Execution: Select Its Declared Template".into()))?;
    let runtime =
        host.inner.runtime.get().and_then(Weak::upgrade).ok_or_else(|| Error::Invalid("Start Execution: Assemble the Runtime".into()))?;
    let plugins = host.inner.library_plugins.get().ok_or_else(|| Error::Invalid("Start Execution: Assemble Plugins".into()))?;
    let Streams { mut owners, written, .. } = host.streams(&entry, &case.streams).await?;
    let own_streams = owners.remove(&entry.name).unwrap_or_default();
    let (time, controller) = ExecutionTime::open(host.inner.settings.clock.as_ref());
    control.attach(time.clone())?;
    host.inner.store.open_streams(&execution, &case.streams)?;
    let frozen = Declarations::decode(host.inner.store.cut(&execution)?.execution.catalog.as_slice())?;
    let sampled = case.streams.iter().filter(|stream| !written.contains(stream)).cloned().collect::<Vec<_>>();
    let scope = SampleScope::new(&frozen, &sampled)?;
    lock(&host.inner.sample_scopes)?.insert(execution.clone(), scope);
    let resources = Resources {
        plugin: Arc::new(entry.clone()),
        context: host
            .inner
            .context
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| Error::Invalid("Start Execution: Assemble the Host Context Before Running".into()))?,
        store: host.inner.store.clone(),
        execution: execution.clone(),
        capturing_executions: Vec::new(),
        step: String::new(),
        operation: String::new(),
        attempt: Arc::new(AtomicU32::new(0)),
        clock: time.clone(),
        prompts: host.inner.prompts.clone(),
        written: Arc::new(Writers::new(written)),
    };
    let mut call_context = OperationHost::context(&runtime.operations).clone();
    call_context.insert(time.clone()).map_err(|source| Error::Invalid(format!("Bind Execution Samples: {source}")))?;
    call_context.insert(resources.clone()).map_err(|source| Error::Invalid(format!("Bind Execution Samples: {source}")))?;
    // Each Owner's Observer Failures and Recoveries Become Notes While the Execution Runs.
    let (mut observer_notes, stop_notes) = (JoinSet::new(), CancellationToken::new());
    let mut trailing = Vec::new();
    let notes_context = Context {
        caller: Some(resources.clone()),
        ..resources.context.as_ref().clone()
    };
    // Bind Each Installed Owner Through the Library's Existing Activation Path.
    for (owner, streams) in std::iter::once((entry.name.clone(), own_streams)).chain(owners) {
        let mut owner_resources = resources.clone();
        owner_resources.plugin = Arc::new(if owner == entry.name { entry.clone() } else { host.entry(&owner).await? });
        let mut owner_context = call_context.clone();
        owner_context.remove::<Resources>();
        owner_context.insert(owner_resources.clone()).map_err(|source| Error::Invalid(format!("Bind Execution Samples: {source}")))?;
        let activation = plugins
            .activation(owner)
            .await
            .map_err(|source| stream_failure("Start Execution", &source).unwrap_or_else(|| Error::ComposedStartup(Box::new(source))))?;
        let mut binding = runtime
            .bind_grpc(&activation, &execution, time.clock.clone(), &owner_context)
            .await
            .map_err(|source| stream_failure("Start Execution", &source).unwrap_or_else(|| Error::ComposedStartup(Box::new(source))))?;
        if let Some(reports) = binding.observer_reports() {
            let context = Context {
                caller: Some(owner_resources),
                ..resources.context.as_ref().clone()
            };
            observer_notes.spawn(note_observer_reports(reports, context, stop_notes.clone()));
        }
        trailing.extend(binding.trailing_gaps());
        active.bindings.push((binding, streams));
    }
    // Close Every Binding on Every Exit Before Removing the Sample Scope.
    let binding = &active.bindings[0].0;
    let prepared: Result<(Resources, Termination, Vec<bool>, Option<String>)> = async {
        let mut dispatch = Dispatch {
            time: time.clone(),
            sample_failures: host.inner.sample_failures.clone(),
            binding,
            resources,
            control: &control,
            controller: controller.map(Arc::new),
        };
        states.push(RunState::Initializing);
        host.set_run_phase(&execution, "initializing")?;
        tokio::select! {
            biased;
            stopped = control.stopped() => { stopped?; },
            _ = dokime_operations::host::evidence::traceability::defaults::write(&dispatch.resources) => {},
        }
        let mut inputs_ready = false;
        // Sample Demand Opens After Initialization, Closes While Paused and Before Evaluation.
        let demand = tokio::sync::Mutex::new(Demand::default());
        let mut evaluated = Vec::new();
        // Stop Cancels the Run Where It Is; Pause Holds Its Clock and Its Sample Demand Until Resume.
        let result: Result<()> = {
            let run = async {
                if let Some(reason) = control.stop_reason()? {
                    return Err(Error::Stopped(reason));
                }
                dokime_operations::host::evidence::traceability::defaults::inputs(&dispatch.resources, template, case)
                    .await
                    .map_err(Error::Inputs)?;
                inputs_ready = true;
                if let Some(operation) = &template.initialize {
                    dispatch
                        .invoke::<_, ExecutionsInitializeResponse>(
                            operation,
                            ExecutionsInitializeRequest {
                                execution: execution.clone(),
                                test_case: Some(case.clone()),
                                origin: Some(origin.clone()),
                            },
                        )
                        .await?;
                }
                // The Plugin Has Registered the Unit, So the Host May Now Grant Its Stream Windows.
                {
                    let mut demand = demand.lock().await;
                    demand.granted = true;
                    if let Err(error) = demand.follow(control.is_paused()?, &active.bindings).await {
                        dispatch.resources.failure("streams", &error, error.cause()).await?;
                        return Err(error);
                    }
                }
                states.push(RunState::Stepping);
                host.set_run_phase(&execution, "stepping")?;
                while let Some((index, mut command)) = control.next(case).await? {
                    let step = &case.steps[index];
                    host.signal_change();
                    let identifier = step
                        .metadata
                        .as_ref()
                        .ok_or_else(|| Error::Invalid("Materialize Steps with Identifiers".into()))?
                        .identifier
                        .clone();
                    // A Resumed Run Samples Again Before Its Step Starts, and Samples Taken Between Steps Belong to Neither.
                    let sampled = async {
                        demand.lock().await.follow(control.is_paused()?, &active.bindings).await?;
                        flush(&active.bindings).await
                    };
                    if let Err(error) = sampled.await {
                        dispatch.resources.failure("streams", &error, error.cause()).await?;
                        return Err(error);
                    }
                    dispatch.resources.step = identifier.clone();
                    let position = dispatch.resources.evidence("step:start", Vec::new(), None).await?;
                    if let Some(command) = &mut command {
                        command.phase = ExecutionCommandPhase::Running as i32;
                        command.attempt_id = Some(format!("{execution}/{position}"));
                        let now = host.now_ns();
                        command.updated_at = Some(Timestamp {
                            seconds: now.div_euclid(1_000_000_000),
                            nanos: now.rem_euclid(1_000_000_000) as i32,
                        });
                        dokime_operations::host::executions::commands::save(&dispatch.resources.context, command).await?;
                    }
                    host.signal_change();
                    let result = dispatch
                        .invoke::<_, StepsExecuteResponse>(
                            &step.operation,
                            StepsExecuteRequest {
                                execution: execution.clone(),
                                step: identifier,
                                test_case: Some(case.clone()),
                                origin: Some(origin.clone()),
                            },
                        )
                        .await;
                    // Rows a Cut-Short Step Already Sent and Samples Taken Until Now Belong to It, So They Land Before Its End.
                    dispatch.resources.written.settle().await;
                    let flushed = flush(&active.bindings).await;
                    if let Err(error) = &flushed {
                        dispatch.resources.failure("streams", error, error.cause()).await?;
                    }
                    let phase = match &result {
                        Ok(_) => ExecutionCommandPhase::Completed,
                        Err(Error::Stopped(reason)) => {
                            dispatch.resources.evidence("step:stopped", reason.as_bytes().to_vec(), None).await?;
                            ExecutionCommandPhase::Interrupted
                        }
                        Err(error) => {
                            dispatch.resources.failure("step", error, error.cause()).await?;
                            ExecutionCommandPhase::Failed
                        }
                    };
                    dispatch.resources.evidence("step:end", Vec::new(), None).await?;
                    if let Some(command) = command {
                        let command = settled(command, phase, result.as_ref().err(), host.now_ns());
                        dokime_operations::host::executions::commands::save(&dispatch.resources.context, &command).await?;
                    }
                    control.complete_step(index)?;
                    host.signal_change();
                    result?;
                    flushed?;
                }
                dispatch.resources.step.clear();
                // Criteria Read Settled Streams: Every Granted Window Is Committed Before Evaluation.
                {
                    let mut demand = demand.lock().await;
                    demand.ended = true;
                    if let Err(error) = demand.close(&active.bindings).await {
                        dispatch.resources.failure("streams", &error, error.cause()).await?;
                        return Err(error);
                    }
                }
                states.push(RunState::Evaluating);
                host.set_run_phase(&execution, "evaluating")?;
                for criterion in &case.criteria {
                    let identifier = criterion
                        .metadata
                        .as_ref()
                        .ok_or_else(|| Error::Invalid("Materialize Criteria with Identifiers".into()))?
                        .identifier
                        .clone();
                    let response = dispatch
                        .invoke::<_, CriteriaEvaluateResponse>(
                            &criterion.operation,
                            CriteriaEvaluateRequest {
                                execution: execution.clone(),
                                criterion: identifier.clone(),
                                test_case: Some(case.clone()),
                                origin: Some(origin.clone()),
                            },
                        )
                        .await;
                    // The Host Judges Every Check, So One Rule Holds in Each Language.
                    let verdict = response.and_then(|response| {
                        response.verdict().map_err(|message| {
                            Error::Plugin(Box::new(Failure {
                                classification: Classification::Permanent as i32,
                                code: "invalid_checks".into(),
                                message: format!(
                                    "Criterion {}: {message}",
                                    criterion.metadata.as_ref().map_or("", |metadata| &metadata.label)
                                ),
                                operation: criterion.operation.clone(),
                                ..Default::default()
                            }))
                        })
                    });
                    let mark = format!("criterion:{identifier}");
                    match &verdict {
                        Ok(verdict) => {
                            dispatch.resources.evidence(&mark, verdict.encode_to_vec(), None).await?;
                        }
                        // A Stopped Evaluation Reached No Result; Only an Error Is Its Own.
                        Err(Error::Stopped(_)) => {}
                        Err(error) => {
                            dispatch.resources.failure(&mark, error, error.cause()).await?;
                        }
                    }
                    host.signal_change();
                    evaluated.push(verdict?.passed);
                }
                Ok(())
            };
            // Pausing Closes the Sample Demand and Resuming Reopens It, So Resumed Samples Sit on a Fresh Wall-Time Grid.
            tokio::select! {
                biased;
                result = run => result,
                Err(error) = follow_pauses(&control, &demand, &active.bindings) => Err(error),
            }
        };
        if let Some(command) = control.take_pending()? {
            let phase = if result.is_ok() { ExecutionCommandPhase::Completed } else { ExecutionCommandPhase::Interrupted };
            let command = settled(command, phase, result.as_ref().err(), host.now_ns());
            dokime_operations::host::executions::commands::save(&dispatch.resources.context, &command).await?;
        }
        let failure = result.err().filter(|error| !matches!(error, Error::Stopped(_)));
        let mut termination = match &failure {
            Some(Error::Plugin(_) | Error::Inputs(_)) => Termination::Failed,
            Some(_) => Termination::Interrupted,
            None if control.stop_reason()?.is_some() => Termination::Stopped,
            None => Termination::Completed,
        };
        let mut reason = failure.as_ref().map(ToString::to_string);
        states.push(RunState::CleaningUp);
        host.set_run_phase(&execution, "cleaning_up")?;
        dispatch.resources.step.clear();
        // A Run That Stopped Early Still Ends Its Demand Before Cleanup Ends the Unit.
        if let Err(error) = demand.into_inner().close(&active.bindings).await {
            termination = Termination::Interrupted;
            reason.get_or_insert_with(|| error.to_string());
            dispatch.resources.failure("streams", &error, error.cause()).await?;
        }
        // Cleanup must run even after the run token fires.
        let cleanup_control = RunControl::default();
        if inputs_ready && let Some(operation) = &template.cleanup {
            dispatch.control = &cleanup_control;
            let cleanup = dispatch
                .invoke::<_, ExecutionsCleanupResponse>(
                    operation,
                    ExecutionsCleanupRequest {
                        execution: execution.clone(),
                        termination: termination as i32,
                        test_case: Some(case.clone()),
                        origin: Some(origin.clone()),
                    },
                )
                .await;
            if let Err(error) = cleanup {
                termination = Termination::Interrupted;
                reason.get_or_insert_with(|| error.to_string());
                dispatch.resources.failure("cleanup", &error, error.cause()).await?;
            }
        }
        if let Some(error) = failure {
            dispatch.resources.failure("execution", &error, error.cause()).await?;
        }
        Ok((dispatch.resources, termination, evaluated, reason))
    }
    .await;
    let closed = active.close().await;
    // Closed Bindings Report Nothing More; Note What They Reported While the Execution Is Still Open.
    stop_notes.cancel();
    let mut noted = BTreeSet::new();
    while let Some(streams) = observer_notes.join_next().await {
        noted.extend(streams.unwrap_or_default());
    }
    // A Gap a Stream Ended On Has No Later Row to Carry It Into Storage.
    for mut gaps in trailing {
        while let Ok(TrailingGap { stream, gap }) = gaps.try_recv() {
            let evidence = gap_evidence(&stream, &gap, host.now_ns());
            if let Err(error) = host.inner.store.append(&execution, evidence).await {
                let action = format!("Ingest Execution Samples: Record a Stream Gap: {error}; Rerun the Execution");
                lock(&host.inner.sample_failures)?.insert(execution.clone(), action);
            }
        }
    }
    if let Err(error) = note_missed_samples(&host.inner.store, &notes_context, &execution, &noted).await {
        tracing::warn!(%execution, %error, "Note Missed Samples: The Streams' Gaps Still Record the Holes");
    }
    host.settle_content(&execution).await;
    // Keep the Run's Failure First and Attach a Failed Close.
    let (resources, mut termination, evaluated, mut reason) = match prepared {
        Ok(prepared) => prepared,
        Err(error) => {
            return Err(match closed {
                Ok(()) => error,
                Err(close) => Error::Unsettled {
                    run: Box::new(error),
                    close: Box::new(close),
                },
            });
        }
    };
    // A Stream Failure Found After the Last Invocation Still Names Its Stream and Action in the Outcome.
    if let Err(error) = closed {
        termination = Termination::Interrupted;
        resources.failure("streams", &error, error.cause()).await?;
        reason.get_or_insert_with(|| error.to_string());
    }
    let failed = lock(&host.inner.sample_failures)?.remove(&execution);
    if let Some(source) = failed {
        termination = Termination::Interrupted;
        resources.failure("streams", &source, None).await?;
        reason.get_or_insert(source);
    }
    // A Forgotten Observer Looks Like a Stream the Steps Write; a Run Cut Short May Not Have Reached the Step That Does.
    if termination == Termination::Completed {
        for stream in resources.written.unwritten().await {
            let warning = LogsAppendRequest {
                execution: execution.clone(),
                severity: Severity::Warning as i32,
                message: format!(
                    "Stream {stream} Has No Samples: No Step Wrote to It and No Observer Feeds It; Write It With ctx.sample, List Its Observer, or Remove It From streams"
                ),
                ..Default::default()
            };
            resources.evidence("log", warning.encode_to_vec(), None).await?;
        }
    }
    let finality = resources.context.administration.lock().await;
    host.inner.store.close_streams(&execution)?;
    if matches!(termination, Termination::Completed | Termination::Stopped)
        && let Some(stop) = control.stop_reason()?
    {
        termination = Termination::Stopped;
        reason = Some(stop.into());
    }
    let attribution = if termination == Termination::Failed {
        Attribution::Evaluated(EvaluatedOutcome {
            status: ResultStatus::Failed as i32,
            reason: reason.unwrap_or_default(),
        })
    } else if termination == Termination::Completed && !evaluated.is_empty() {
        Attribution::Evaluated(EvaluatedOutcome {
            status: if evaluated.iter().all(|passed| *passed) { ResultStatus::Passed } else { ResultStatus::Failed } as i32,
            reason: String::new(),
        })
    } else {
        Attribution::NotEvaluated(UnevaluatedOutcome {
            termination: termination as i32,
            reason: reason.unwrap_or_else(|| "No Evaluated Criteria".into()),
        })
    };
    host.inner.store.close(&execution, termination, ExecutionOutcome { attribution: Some(attribution) }).await?;
    drop(finality);
    host.inner.store.seal(&execution, clock::date(host.inner.settings.clock.now_ns()).into())?;
    states.push(RunState::Sealed);
    tracing::info!(execution = %execution, ?termination, "Sealed Execution");
    Ok((execution, states))
}

/* === Tests === */
