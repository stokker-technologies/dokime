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
use std::error;
use std::sync::{Arc, Weak, atomic::AtomicU32};

// Third Party Imports
use harmos_protocol::host::PluginEntry;
use harmos_protocol::model::Declarations;
use harmos_runtime::operations::OperationHost;
use harmos_runtime::plugin::grpc::{self, ObserverReport, ScopedBinding};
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
    streams::{ExecutionTime, SampleScope},
};
use dokime_operations::Resources;
use dokime_operations::host::Context;
use dokime_operations::host::evidence::notes;
use dokime_operations::host::reports;
use dokime_protocol::host::CyclePhase;
use dokime_protocol::host::evidence::{NoteWritable, NotesCreateRequest};
use dokime_protocol::host::execution_outcome::Attribution;
use dokime_protocol::host::executions::ExecutionCommandPhase;
use dokime_protocol::host::{EvaluatedOutcome, ExecutionMode, ExecutionOutcome, ResultStatus, UnevaluatedOutcome};
use dokime_protocol::model::origin;
use dokime_protocol::model::{Origin, Suites, Termination};
use dokime_protocol::plugin::{
    CriteriaEvaluateRequest, CriteriaEvaluateResponse, ExecutionsCleanupRequest, ExecutionsCleanupResponse, ExecutionsInitializeRequest,
    ExecutionsInitializeResponse, StepsExecuteRequest, StepsExecuteResponse,
};
use dokime_storage::{Execution, ExecutionSnapshot, ExecutionState, OutcomeCounts, Store};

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
    opened: bool,
    /// A Pause Closed the Demand; Resume Reopens It.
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

pub(crate) async fn start(host: ExecutionManager, origins: Vec<Origin>) -> Result<Cycle> {
    if origins.is_empty() {
        return Err(Error::Invalid("Materialize at Least One Test Case Before Starting a Cycle".into()));
    }
    let identifier = uuid::Uuid::now_v7().to_string();
    let mut prepared = Vec::new();
    for mut origin in origins {
        let Some(origin::Kind::PluginRun(mut run)) = origin.kind.take() else {
            return Err(Error::Invalid("Start Cycles with PluginRun Origins; Import Evidence Separately".into()));
        };
        run.validate().map_err(Error::Invalid)?;
        let entry = host.entry(&run.plugin).await?;
        let digest = &entry
            .description
            .as_ref()
            .unwrap()
            .declarations
            .as_ref()
            .ok_or_else(|| Error::Invalid("Reconnect the Plugin Catalog".into()))?
            .digest;
        if &run.digest != digest || run.started_at != entry.description.as_ref().unwrap().started_at {
            origin = host.materialize(&run.plugin, &run.template, run.test_case.take().unwrap().parameters).await?;
        } else {
            origin.kind = Some(origin::Kind::PluginRun(run));
        }
        let Some(origin::Kind::PluginRun(run)) = origin.kind.as_ref() else { unreachable!() };
        let catalog = host.streams(&entry, &run.test_case.as_ref().unwrap().streams).await?.catalog;
        prepared.push((uuid::Uuid::now_v7().to_string(), origin, entry, catalog));
    }
    let (operator, machine) = dokime_operations::host::settings::preferences::workstation(&*host.context("Start Cycle")?).await?;
    let admitted: Vec<_> = prepared
        .iter()
        .map(|(execution, origin, _, catalog)| Execution {
            identifier: execution.clone(),
            cycle: identifier.clone(),
            origin: Some(origin.clone()),
            catalog: catalog.encode_to_vec(),
            operator: operator.clone(),
            machine: machine.clone(),
            ..Default::default()
        })
        .collect();
    host.register_cycle(&identifier).await?;
    host.inner.store.create_executions(&admitted)?;
    let executions = admitted.iter().map(|execution| execution.identifier.clone()).collect();
    {
        let mut active = lock(&host.inner.active)?;
        for (execution, _, entry, _) in &prepared {
            active.insert(
                execution.clone(),
                Active {
                    plugin: entry.name.clone(),
                    cancellation: CancellationToken::new(),
                    control: Arc::new(RunControl::default()),
                },
            );
        }
    }
    let prepared = prepared.into_iter().map(|(execution, origin, entry, _)| (execution, origin, entry)).collect();
    launch(host, identifier, executions, prepared)
}

pub(crate) async fn start_existing_mode(host: ExecutionManager, execution: &str, mode: ExecutionMode) -> Result<Cycle> {
    let cut = host.inner.store.cut(execution)?;
    let context = host.context("Start Execution")?;
    if let Some(cycle) = dokime_operations::host::cycles::stored::get(&context, &cut.execution.cycle).await?
        && (cycle.sealed || cycle.phase == CyclePhase::Sealing as i32)
    {
        return Err(Error::Invalid(format!(
            "Start Execution {execution}: Cycle {} Is Sealed or Sealing; Create a New Cycle",
            cycle.cycle_id
        )));
    }
    if !can_start(&cut, host.is_active(execution)?) {
        return Err(Error::Invalid("Start Execution: Select Unstarted Open PluginRun Evidence; Rerun Sealed Evidence Separately".into()));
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
    host.register_cycle(&cut.execution.cycle).await?;
    let current = host.inner.store.cut(execution)?;
    {
        let mut active = lock(&host.inner.active)?;
        if !can_start(&current, active.contains_key(execution)) {
            return Err(Error::Invalid(
                "Start Execution: Reload Controls and Select Unstarted Open PluginRun Evidence Without an Active Run".into(),
            ));
        }
        active.insert(
            execution.into(),
            Active {
                plugin: run.plugin.clone(),
                cancellation: CancellationToken::new(),
                control: Arc::new(if mode == ExecutionMode::Interactive { RunControl::interactive() } else { RunControl::default() }),
            },
        );
    }
    launch(host, cut.execution.cycle, vec![execution.into()], vec![(execution.into(), origin, entry)])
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
    let mut causes = vec![source.to_string()];
    let mut cause = error::Error::source(source);
    while let Some(next) = cause {
        causes.push(next.to_string());
        cause = next.source();
    }
    let streams = streams.join(", ");
    Error::Invalid(format!("{action}: Streams {streams}: {}; Rerun the Execution", causes.join(": ")))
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
            Some(grpc::Error::LoadDeadline { plugin, timeout, .. }) => Some(format!(
                "{action}: Plugin {plugin} Did Not Load Within {timeout:?}, the Plugins Operation Timeout; Check Its Startup Logs and \
                 Make It Start Faster, Then Rerun the Execution"
            )),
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
/// After `stop` the reports already sent are still noted, then the task ends.
async fn note_observer_reports(mut reports: UnboundedReceiver<ObserverReport>, context: Context, stop: CancellationToken) {
    for index in 0_u64.. {
        let report = tokio::select! {
            biased;
            report = reports.recv() => report,
            () = stop.cancelled() => reports.try_recv().ok(),
        };
        let Some(ObserverReport { stream, error, skipped, recovered, .. }) = report else { return };
        let mut message = if recovered {
            format!("Observer {stream} Recovered; Its Hole of {skipped} Samples Is Recorded as a Gap in the Stream. Cause: {error}")
        } else {
            format!(
                "Observer {stream} Failed; Its Samples Stay a Hole Until It Recovers. Check What It Samples, or Declare It Strict to \
                 Fail the Execution Instead. Cause: {error}"
            )
        };
        let mut bound = context.settings.message_bytes / 2;
        if message.len() > bound {
            while !message.is_char_boundary(bound) {
                bound -= 1;
            }
            message.truncate(bound);
        }
        let request = NotesCreateRequest {
            value: Some(NoteWritable { message }),
            request_id: format!("observer:{stream}:{index}"),
            ..Default::default()
        };
        if let Err(error) = notes::create::handle(&context, request).await {
            tracing::warn!(%stream, %error, "Note Observer Report: The Stream's Gap Still Records the Hole");
        }
    }
}

fn launch(
    host: ExecutionManager, identifier: String, executions: Vec<String>, prepared: Vec<(String, Origin, PluginEntry)>,
) -> Result<Cycle> {
    host.track(&executions)?;
    let (send, result) = oneshot::channel();
    let store = host.inner.store.clone();
    let owner = host.clone();
    let observed = executions.clone();
    owner.spawn(async move {
        let result = async {
            let mut workers = JoinSet::new();
            for (index, (execution, origin, entry)) in prepared.into_iter().enumerate() {
                let host = host.clone();
                workers.spawn(async move {
                    let result = drive(host.clone(), execution.clone(), origin, entry).await;
                    if result.is_err() {
                        host.settled(&execution).await?;
                        let cut = host.inner.store.cut(&execution)?;
                        if cut.state == ExecutionState::Open {
                            host.settle_content(&execution).await;
                            host.inner.store.close_streams(&execution)?;
                            host.inner
                                .store
                                .close(
                                    &execution,
                                    Termination::Interrupted,
                                    ExecutionOutcome {
                                        attribution: Some(Attribution::NotEvaluated(UnevaluatedOutcome {
                                            termination: Termination::Interrupted as i32,
                                            reason: "Execution Infrastructure Failed; Inspect the Host Diagnostic".into(),
                                        })),
                                    },
                                )
                                .await?;
                            host.inner.store.seal(&execution, clock::date(host.inner.settings.clock.now_ns()).into())?;
                        }
                    }
                    host.finish_progress(&execution, result.as_ref().err().map(ToString::to_string))?;
                    Ok::<_, Error>((index, result))
                });
            }
            let mut settled = Vec::new();
            let mut failure = None;
            while let Some(result) = workers.join_next().await {
                match result {
                    Ok(Ok((index, result))) => match result {
                        Ok(result) => settled.push((index, result)),
                        Err(error) => {
                            failure.get_or_insert(error);
                        }
                    },
                    Ok(Err(error)) => {
                        failure.get_or_insert(error);
                    }
                    Err(error) => {
                        failure.get_or_insert(Error::Join(error));
                    }
                }
            }
            if let Some(error) = failure {
                return Err(error);
            }
            settled.sort_by_key(|(index, _)| *index);
            let mut executions = Vec::new();
            let mut outcomes = Vec::new();
            let mut states = Vec::new();
            for (_, (execution, execution_states)) in settled {
                outcomes.extend(host.inner.store.cut(&execution)?.execution.outcome);
                executions.push(execution);
                states.extend(execution_states);
            }
            let counts = OutcomeCounts::from_outcomes(outcomes.iter());
            Ok(Completed { executions, states, counts })
        }
        .await;
        // Settle Every Admitted Execution Even If a Worker Failed to Join; the Cycle's Executions Settle Together.
        let mut result = result;
        let mut settling = JoinSet::new();
        for execution in observed.clone() {
            let host = host.clone();
            settling.spawn(async move {
                let settled = settle_admitted(&host, &execution).await;
                let finished = host.finish_progress(&execution, settled.as_ref().err().map(ToString::to_string));
                settled.and(finished)
            });
        }
        while let Some(settled) = settling.join_next().await {
            if let Err(error) = settled.map_err(Error::Join).and_then(|settled| settled) {
                result = Err(error);
            }
        }
        // Every Termination Freezes Its Reports, All at Once; an Evidence Archive Copies Files Only When an Export Asks for It.
        if let Some(context) = host.inner.context.get().and_then(Weak::upgrade)
            && !context.host.shutting_down()
        {
            let mut freezing = JoinSet::new();
            for execution in
                observed.iter().filter(|execution| host.inner.store.cut(execution).is_ok_and(|cut| cut.state == ExecutionState::Sealed))
            {
                let (context, execution) = (context.clone(), execution.clone());
                freezing.spawn(async move {
                    if let Err(error) = reports::create::freeze(&context, &execution).await {
                        tracing::warn!(%execution, %error, "Freeze Report: Download Creates It on Demand");
                    }
                });
            }
            while freezing.join_next().await.is_some() {}
        }
        let _ = send.send(result);
    })?;
    Ok(Cycle { identifier, executions, store, result })
}

/// Close the Sample Demand While the Run Is Paused and Reopen It on Resume; Returns Only on a Failure.
async fn follow_pauses(control: &RunControl, demand: &tokio::sync::Mutex<Demand>, bindings: &[(ScopedBinding, Vec<String>)]) -> Result<()> {
    let mut paused = false;
    loop {
        paused = control.pause_changed(paused).await?;
        let mut demand = demand.lock().await;
        if demand.ended {
            continue;
        }
        if paused {
            demand.close(bindings).await?;
            demand.held = true;
        } else if demand.held && !control.stop_requested()? {
            demand.held = false;
            demand.open(bindings).await?;
        }
    }
}

/// Close and Seal an Admitted Execution Its Worker Left Open, Once Its Run Has Drained.
async fn settle_admitted(host: &ExecutionManager, execution: &str) -> Result<()> {
    // A Failed Worker's Binding Drains Before Its Streams Close.
    host.settled(execution).await?;
    if host.inner.store.cut(execution).is_ok_and(|cut| cut.state == ExecutionState::Open) {
        host.settle_content(execution).await;
    }
    let context = host.inner.context.get().and_then(Weak::upgrade);
    let _finality = match context.as_ref() {
        Some(context) => Some(context.administration.lock().await),
        None => None,
    };
    if host.inner.store.cut(execution)?.state == ExecutionState::Open {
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
        host.inner.store.seal(execution, clock::date(host.inner.settings.clock.now_ns()).into())?;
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
    let cancellation = lock(&host.inner.active)?.get(&execution).unwrap().cancellation.clone();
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
    let mut owners = host.streams(&entry, &case.streams).await?.owners;
    let own_streams = owners.remove(&entry.name).unwrap_or_default();
    let (time, controller) = ExecutionTime::open(host.inner.settings.clock.as_ref());
    control.attach(time.clone())?;
    host.inner.store.open_streams(&execution, &case.streams)?;
    let frozen = Declarations::decode(host.inner.store.cut(&execution)?.execution.catalog.as_slice())?;
    let scope = SampleScope::new(&frozen, &case.streams)?;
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
    };
    let mut call_context = OperationHost::context(&runtime.operations).clone();
    call_context.insert(time.clone()).map_err(|source| Error::Invalid(format!("Bind Execution Samples: {source}")))?;
    call_context.insert(resources.clone()).map_err(|source| Error::Invalid(format!("Bind Execution Samples: {source}")))?;
    // Each Owner's Observer Failures and Recoveries Become Notes While the Execution Runs.
    let (mut observer_notes, stop_notes) = (JoinSet::new(), CancellationToken::new());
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
        active.bindings.push((binding, streams));
    }
    // Close Every Binding on Every Exit Before Removing the Sample Scope.
    let binding = &active.bindings[0].0;
    let prepared: Result<(Resources, Termination, Vec<bool>, Result<()>)> = async {
        let mut dispatch = Dispatch {
            time: time.clone(),
            sample_failures: host.inner.sample_failures.clone(),
            binding,
            resources,
            cancellation: cancellation.clone(),
            controller: controller.map(Arc::new),
        };
        states.push(RunState::Initializing);
        host.set_run_phase(&execution, "initializing")?;
        let mut initialization_started = template.initialize.is_none();
        // Sample Demand Opens After Initialization, Closes While Paused and Before Evaluation.
        let demand = tokio::sync::Mutex::new(Demand::default());
        let mut evaluated = Vec::new();
        // Stop Cancels the Run Where It Is; Pause Holds Its Clock and Its Sample Demand Until Resume.
        let result: Result<()> = {
            let run = async {
                if dispatch.cancellation.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                if let Some(operation) = &template.initialize {
                    initialization_started = true;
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
                    if control.is_paused()? {
                        demand.held = true;
                    } else if let Err(error) = demand.open(&active.bindings).await {
                        dispatch.resources.failure("streams", &error).await?;
                        return Err(error);
                    }
                }
                states.push(RunState::Stepping);
                host.set_run_phase(&execution, "stepping")?;
                while let Some((index, mut command)) = control.next(case, &dispatch.cancellation).await? {
                    let step = &case.steps[index];
                    host.signal_change();
                    let identifier = step
                        .metadata
                        .as_ref()
                        .ok_or_else(|| Error::Invalid("Materialize Steps with Identifiers".into()))?
                        .identifier
                        .clone();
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
                    dispatch.resources.evidence("step:end", Vec::new(), None).await?;
                    if let Err(error) = &result {
                        dispatch.resources.failure("step", error).await?;
                    }
                    if let Some(mut command) = command {
                        command.phase =
                            if result.is_ok() { ExecutionCommandPhase::Completed } else { ExecutionCommandPhase::Failed } as i32;
                        command.detail = result.as_ref().err().map(ToString::to_string);
                        let now = host.now_ns();
                        command.updated_at = Some(Timestamp {
                            seconds: now.div_euclid(1_000_000_000),
                            nanos: now.rem_euclid(1_000_000_000) as i32,
                        });
                        dokime_operations::host::executions::commands::save(&dispatch.resources.context, &command).await?;
                    }
                    control.complete_step(index)?;
                    host.signal_change();
                    result?;
                }
                dispatch.resources.step.clear();
                // Criteria Read Settled Streams: Every Granted Window Is Committed Before Evaluation.
                {
                    let mut demand = demand.lock().await;
                    demand.ended = true;
                    if let Err(error) = demand.close(&active.bindings).await {
                        dispatch.resources.failure("streams", &error).await?;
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
                    let response: CriteriaEvaluateResponse = dispatch
                        .invoke(
                            &criterion.operation,
                            CriteriaEvaluateRequest {
                                execution: execution.clone(),
                                criterion: identifier.clone(),
                                test_case: Some(case.clone()),
                                origin: Some(origin.clone()),
                            },
                        )
                        .await?;
                    dispatch.resources.evidence(&format!("criterion:{identifier}"), response.encode_to_vec(), None).await?;
                    evaluated.push(response.passed);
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
        if let Some(mut command) = control.take_pending()? {
            command.phase = if result.is_ok() { ExecutionCommandPhase::Completed } else { ExecutionCommandPhase::Interrupted } as i32;
            dokime_operations::host::executions::commands::save(&dispatch.resources.context, &command).await?;
        }
        // A Stopped Run Ends Where It Was; Its Cancelled Work Is the Stop, Not a Failure.
        let result = match result {
            Err(Error::Cancelled) if control.stop_requested()? => Ok(()),
            result => result,
        };
        let mut termination = match &result {
            Ok(()) if control.stop_requested()? => Termination::Stopped,
            Ok(()) => Termination::Completed,
            Err(Error::Cancelled) => Termination::Cancelled,
            Err(Error::Plugin(_)) => Termination::Failed,
            Err(_) => Termination::Interrupted,
        };
        states.push(RunState::CleaningUp);
        host.set_run_phase(&execution, "cleaning_up")?;
        dispatch.cancellation = CancellationToken::new();
        dispatch.resources.step.clear();
        // A Run That Stopped Early Still Ends Its Demand Before Cleanup Ends the Unit.
        if let Err(error) = demand.into_inner().close(&active.bindings).await {
            termination = Termination::Interrupted;
            dispatch.resources.failure("streams", &error).await?;
        }
        if initialization_started && let Some(operation) = &template.cleanup {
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
                dispatch.resources.failure("cleanup", &error).await?;
            }
        }
        if let Err(error) = &result {
            dispatch.resources.failure("execution", error).await?;
        }
        Ok((dispatch.resources, termination, evaluated, result))
    }
    .await;
    let closed = active.close().await;
    // Closed Bindings Report Nothing More; Note What They Reported While the Execution Is Still Open.
    stop_notes.cancel();
    while observer_notes.join_next().await.is_some() {}
    host.settle_content(&execution).await;
    // Keep the Run's Failure First and Attach a Failed Close.
    let (resources, mut termination, evaluated, result) = match prepared {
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
    let mut interruption = None;
    if let Err(error) = closed {
        termination = Termination::Interrupted;
        resources.failure("streams", &error).await?;
        interruption = Some(error.to_string());
    }
    let failed = lock(&host.inner.sample_failures)?.remove(&execution);
    if let Some(source) = failed {
        termination = Termination::Interrupted;
        resources.failure("streams", &source).await?;
        interruption.get_or_insert(source);
    }
    let _finality = resources.context.administration.lock().await;
    host.inner.store.close_streams(&execution)?;
    if termination == Termination::Completed && control.stop_requested()? {
        termination = Termination::Stopped;
    }
    let attribution = if termination == Termination::Failed {
        Attribution::Evaluated(EvaluatedOutcome {
            status: ResultStatus::Failed as i32,
            reason: result.as_ref().err().map_or_else(String::new, ToString::to_string),
        })
    } else if termination == Termination::Completed && !evaluated.is_empty() {
        Attribution::Evaluated(EvaluatedOutcome {
            status: if evaluated.iter().all(|passed| *passed) { ResultStatus::Passed } else { ResultStatus::Failed } as i32,
            reason: String::new(),
        })
    } else {
        Attribution::NotEvaluated(UnevaluatedOutcome {
            termination: termination as i32,
            reason: result.as_ref().err().map(ToString::to_string).or(interruption).unwrap_or_else(|| {
                if termination == Termination::Stopped { "Execution Stopped by the Operator" } else { "No Evaluated Criteria" }.into()
            }),
        })
    };
    host.inner.store.close(&execution, termination, ExecutionOutcome { attribution: Some(attribution) }).await?;
    host.inner.store.seal(&execution, clock::date(host.inner.settings.clock.now_ns()).into())?;
    states.push(RunState::Sealed);
    tracing::info!(execution = %execution, ?termination, "Sealed Execution");
    Ok((execution, states))
}

/* === Tests === */
