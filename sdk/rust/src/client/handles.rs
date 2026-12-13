/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bound Client Handles

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    any::TypeId,
    collections::HashMap,
    future::Future,
    io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

// Third Party Imports
use harmos::plugin::Listener;
use harmos_protocol::model::Failure;
use sha2::{Digest, Sha256};
use tokio::{fs, signal, sync::Mutex, task::JoinSet};
use tonic::Code;

// Local Imports
use super::mutations::{
    self, ArtifactCreateOptions, CycleCreateOptions, CycleSealOptions, ExecutionCancelOptions, ExecutionCreateOptions,
    ExecutionSealOptions, ExecutionStartOptions, ExecutionStopOptions, NoteCreateOptions,
};
use super::{
    CaseSummary, CycleFilter, CycleOrder, CyclePhase, CycleSelection, CycleSummary, EvidenceSubject, ExecutionBinding, ExecutionDetail,
    ExecutionMode, ExecutionOutcome, ProgressWatchResponse, RegisteredSelection, ResultStatus, SelectionPlan, evidence_subject,
    execution_outcome,
};
use super::{
    CasesCreateOptions, CasesGetOptions, CasesParametersOptions, ContentArtifactsCreateOptions, CyclesCreateOptions, CyclesGetOptions,
    CyclesSealOptions, CyclesWatchOptions, EvidenceArchiveOptions, EvidenceNotesCreateOptions, ExecutionsCancelOptions,
    ExecutionsCreateOptions, ExecutionsGetOptions, ExecutionsProgressWatchOptions, ExecutionsSealOptions, ExecutionsStartOptions,
    ExecutionsStopOptions, FilesGetOptions, FilesReadOptions,
};
use super::{
    CasesListOptions, CyclesListOptions, ExecutionFilter, ExecutionOrder, ExecutionSelection, ExecutionState, ExecutionsListOptions,
};
use super::{PluginsDeleteOptions, PluginsGetOptions, PluginsListOptions};
use super::{ReportSubject, ReportsCreateOptions, report_subject};
use super::{
    Watching,
    queries::Paging,
    reactions::{self, Reactions},
    reconnect::{Reconnect, settle},
};
use crate::{
    AnnotationOwner, AnnotationOwnerOwner, ArtifactMetadata, ArtifactScope, Classification, Client, Error, ExecutionNoteOwner,
    FileReference, Message, Metadata, NoteWritable, OperatorNote, PageRequest, Plugin, Result, Termination, Value, annotation_owner_owner,
};
use harmos_protocol::host::{PluginEntry, PluginPlacement, PluginRemote, PluginState, PluginValue, plugin_placement};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Default)]
pub(super) struct Lifetime {
    closed: AtomicBool,
    owned: Mutex<Vec<OwnedRegistration>>,
    // Close Ends the Follows Feeding Execution Handlers.
    follows: std::sync::Mutex<JoinSet<()>>,
}

struct OwnedRegistration {
    identifier: String,
    listener: Listener,
    bindings: Vec<(TypeId, String, String)>,
}

#[derive(Default)]
pub struct PluginRegisterOptions {
    pub address: Option<String>,
    pub request_id: Option<String>,
}

pub struct Plugins {
    client: Client,
}

#[derive(Clone)]
pub struct RegisteredPlugin {
    client: Client,
    entry: PluginEntry,
    detached: Arc<AtomicBool>,
}

pub struct Cases {
    client: Client,
}
pub struct Cycles {
    client: Client,
}
pub struct Executions {
    client: Client,
}

#[derive(Default)]
pub struct CyclesQuery {
    pub label: String,
    pub phases: Vec<CyclePhase>,
    pub page_size: u32,
}

#[derive(Default)]
pub struct ExecutionsQuery {
    pub cycle: String,
    pub templates: Vec<String>,
    pub states: Vec<ExecutionState>,
    pub page_size: u32,
}

#[derive(Clone)]
pub struct Case {
    client: Client,
    identifier: String,
    label: String,
    suite: String,
    template: String,
    cycle: String,
}

#[derive(Clone)]
pub struct Cycle {
    client: Client,
    identifier: String,
    label: String,
    phase: CyclePhase,
}

#[derive(Clone)]
pub struct Execution {
    pub(super) client: Client,
    identifier: String,
    pub cycle: Cycle,
    pub case: Case,
    pub(super) reactions: Arc<Reactions>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub status: ResultStatus,
    pub attribution: Attribution,
    pub reason: String,
    pub termination: Option<Termination>,
    pub importer: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    pub phase: String,
    pub completed: u64,
    pub total: u64,
    pub label: String,
    pub sealed: bool,
}

// Dropping This Value Closes Observation, Never the Execution.
pub struct ProgressStream {
    execution: Execution,
    start: bool,
    watch: Option<Watching<ProgressWatchResponse>>,
    sealed: bool,
    last: Option<Progress>,
    reconnect: Reconnect,
    interrupt: Interrupt,
}

/* === Enums === */

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attribution {
    NotEvaluated,
    Evaluated,
    Declared,
}

// While run() Is Polled, the First Ctrl+C or Ctrl+Break Requests Stop and the Second Ends the Stream.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Ignored,
    Listening,
    Stopping,
}

/* === Traits === */

/* === Implementations === */

impl Client {
    pub(super) fn ensure_open(&self) -> Result<()> {
        if self.lifetime.closed.load(Ordering::Acquire) {
            return Err(Error::Invalid("Use Client: Connect a New Client After Close".into()));
        }
        Ok(())
    }
    pub(super) fn spawn_follow(&self, task: impl Future<Output = ()> + Send + 'static) {
        let mut follows = self.lifetime.follows.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while follows.try_join_next().is_some() {}
        follows.spawn(task);
    }
    pub fn plugins(&self) -> Plugins {
        Plugins { client: self.clone() }
    }
    pub fn cases(&self) -> Cases {
        Cases { client: self.clone() }
    }
    pub fn cycles(&self) -> Cycles {
        Cycles { client: self.clone() }
    }
    pub fn executions(&self) -> Executions {
        Executions { client: self.clone() }
    }
    pub async fn cycle(&self, label: impl Into<String>) -> Result<Cycle> {
        self.cycle_with(label, CycleCreateOptions::default()).await
    }
    pub async fn cycle_with(&self, label: impl Into<String>, options: CycleCreateOptions) -> Result<Cycle> {
        self.ensure_open()?;
        let reply = self
            .resources
            .cycles
            .create_with(
                Vec::new(),
                Metadata {
                    label: label.into(),
                    ..Default::default()
                },
                false,
                "",
                CyclesCreateOptions {
                    request_id: Some(mutations::request_id(options.request_id)?),
                    context: self.context.clone(),
                },
            )
            .await?;
        Cycle::bind(self.clone(), reply.cycle.ok_or_else(|| invalid("Create Cycle", "Return a Bound Cycle"))?)
    }
    pub async fn close(&self) -> Result<()> {
        let mut owned = self.lifetime.owned.lock().await;
        let mut failures = Vec::new();
        // Registered Entries Outlive Their Process: the Host Shows Them Offline Until the Plugin Registers Again.
        for registration in owned.iter_mut() {
            if let Err(error) = registration.listener.close().await {
                failures.push(error.to_string());
            }
        }
        if !failures.is_empty() {
            return Err(invalid("Close Client", &format!("Resolve Cleanup Failures and Retry Close: {}", failures.join("; "))));
        }
        owned.clear();
        self.lifetime.closed.store(true, Ordering::Release);
        self.lifetime.follows.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).abort_all();
        Ok(())
    }
}

impl Plugins {
    pub async fn register(&self, plugin: Plugin) -> Result<RegisteredPlugin> {
        self.register_with(plugin, PluginRegisterOptions::default()).await
    }

    pub async fn register_with(&self, plugin: Plugin, options: PluginRegisterOptions) -> Result<RegisteredPlugin> {
        let plugins = Plugins { client: self.client.clone() };
        // A Cancelled Caller Leaves Admission Owned Until Close Stops Its Listener.
        tokio::spawn(async move { plugins.register_owned(plugin, options).await })
            .await
            .map_err(|error| invalid("Register Plugin", &format!("Inspect the Interrupted Registration Task: {error}")))?
    }

    async fn register_owned(&self, plugin: Plugin, options: PluginRegisterOptions) -> Result<RegisteredPlugin> {
        let mut owned = self.client.lifetime.owned.lock().await;
        self.client.ensure_open()?;
        let request_id = mutations::request_id(options.request_id)?;
        let address = options.address.as_deref().unwrap_or("127.0.0.1:0");
        let plugin = plugin.assemble();
        let identifier = plugin.registration_identifier().to_owned();
        let bindings = plugin.template_bindings();
        let plugin = plugin.into_harmos()?.remote();
        let mut listener = plugin.start(address).await?;
        let placement = PluginPlacement {
            kind: Some(plugin_placement::Kind::Remote(PluginRemote {
                url: format!("http://{}", listener.address()),
            })),
        };
        let created = self
            .client
            .resources
            .plugins
            .create_with(
                &identifier,
                placement,
                PluginValue { enabled: true },
                super::PluginsCreateOptions {
                    origin: None,
                    request_id: Some(request_id),
                    sdk_version: Some(env!("CARGO_PKG_VERSION").into()),
                    context: self.client.context.clone(),
                },
            )
            .await;
        let reply = match created {
            Ok(reply) => reply,
            Err(error) => {
                listener.close().await?;
                if let Ok(failure) = <Failure as prost::Message>::decode(error.details())
                    && !failure.message.is_empty()
                {
                    return Err(failure.into());
                }
                return Err(error.into());
            }
        };
        let entry = reply.entry.ok_or_else(|| invalid("Register Plugin", "Return Its Registry Entry"))?;
        owned.push(OwnedRegistration {
            identifier: entry.name.clone(),
            listener,
            bindings,
        });
        let mut registered = RegisteredPlugin {
            client: self.client.clone(),
            entry,
            detached: Arc::new(AtomicBool::new(false)),
        };
        drop(owned);
        let readiness = async {
            if let Some(failure) = registered.entry.failure.clone() {
                return Err(failure.into());
            }
            if !matches!(registered.state()?, PluginState::Ready | PluginState::Connecting) {
                return Err(invalid("Register Plugin", "Resolve the Plugin Activation Failure and Register Again"));
            }
            if registered.state()? == PluginState::Ready {
                return Ok(());
            }
            let mut watch = self
                .client
                .resources
                .plugins
                .watch_with(super::PluginsWatchOptions {
                    name: Some(registered.identifier().into()),
                    context: self.client.context.clone(),
                    ..Default::default()
                })
                .await?;
            while let Some(_frame) = watch.next().await? {
                registered.refresh().await?;
                if let Some(failure) = registered.entry.failure.clone() {
                    return Err(failure.into());
                }
                match registered.state()? {
                    PluginState::Ready => return Ok(()),
                    PluginState::Connecting => {}
                    _ => return Err(invalid("Register Plugin", "Resolve the Plugin Activation Failure and Register Again")),
                }
            }
            Err(invalid("Register Plugin", "Keep the Host Connected Until the Plugin Is Ready"))
        }
        .await;
        // A Failed Registration Stops Only Its Listener; an Existing Entry Stays for the Next Start.
        if let Err(error) = readiness {
            registered.release().await?;
            return Err(error);
        }
        Ok(registered)
    }

    pub async fn list(&self) -> Result<Vec<RegisteredPlugin>> {
        self.client.ensure_open()?;
        let values = self
            .client
            .resources
            .plugins
            .list_with(PluginsListOptions {
                context: self.client.context.clone(),
                ..Default::default()
            })
            .await?;
        Ok(values
            .entries
            .into_iter()
            .map(|entry| RegisteredPlugin {
                client: self.client.clone(),
                entry,
                detached: Arc::new(AtomicBool::new(false)),
            })
            .collect())
    }
    pub async fn get(&self, identifier: &str) -> Result<RegisteredPlugin> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .plugins
            .get_with(
                identifier,
                PluginsGetOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        let entry = reply.entry.ok_or_else(|| invalid("Read Plugin", "Return Its Registry Entry"))?;
        if entry.name.is_empty() {
            return Err(invalid("Read Plugin", "Return Its Registry Identity"));
        }
        Ok(RegisteredPlugin {
            client: self.client.clone(),
            entry,
            detached: Arc::new(AtomicBool::new(false)),
        })
    }
}

impl RegisteredPlugin {
    pub fn identifier(&self) -> &str {
        &self.entry.name
    }
    pub fn label(&self) -> &str {
        self.entry
            .description
            .as_ref()
            .map(|description| description.id.as_str())
            .filter(|value| !value.is_empty())
            .unwrap_or(&self.entry.name)
    }
    pub fn version(&self) -> &str {
        self.entry.description.as_ref().map(|description| description.version.as_str()).unwrap_or_default()
    }
    pub fn state(&self) -> Result<PluginState> {
        PluginState::try_from(self.entry.state).map_err(|_| invalid("Read Plugin", "Return a Known Activation State"))
    }
    pub async fn refresh(&mut self) -> Result<()> {
        let value = self.client.plugins().get(self.identifier()).await?;
        self.entry = value.entry;
        Ok(())
    }
    pub async fn unregister(&self) -> Result<()> {
        if self.detached.load(Ordering::Acquire) {
            return Ok(());
        }
        self.client.ensure_open()?;
        let value = match self.client.plugins().get(self.identifier()).await {
            Ok(value) => value,
            Err(Error::Transport(status)) if status.code() == Code::NotFound => {
                self.detached.store(true, Ordering::Release);
                return self.release().await;
            }
            Err(error) => return Err(error),
        };
        self.client
            .resources
            .plugins
            .delete_with(self.identifier(), value.entry.revision, PluginsDeleteOptions { context: self.client.context.clone() })
            .await?;
        self.detached.store(true, Ordering::Release);
        self.release().await
    }
    async fn release(&self) -> Result<()> {
        let mut owned = self.client.lifetime.owned.lock().await;
        if let Some(index) = owned.iter().position(|registration| registration.identifier == self.identifier()) {
            owned.remove(index).listener.close().await?;
        }
        Ok(())
    }
}

impl Cases {
    pub async fn list(&self) -> Result<Vec<Case>> {
        self.client.ensure_open()?;
        let page = self
            .client
            .resources
            .cases
            .list_with(
                "",
                CasesListOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        page.cases.into_iter().map(|summary| Case::bind(self.client.clone(), summary, String::new())).collect()
    }
    pub async fn materialize<T: 'static>(&self) -> Result<Vec<Case>> {
        self.materialize_with::<T>(super::CaseMaterializeOptions::default()).await
    }
    pub async fn materialize_with<T: 'static>(&self, options: super::CaseMaterializeOptions) -> Result<Vec<Case>> {
        self.client.ensure_open()?;
        let mut matches = Vec::new();
        let owned = self.client.lifetime.owned.lock().await;
        for registration in owned.iter() {
            for (marker, suite, template) in &registration.bindings {
                if *marker == TypeId::of::<T>() {
                    matches.push((suite.clone(), template.clone()));
                }
            }
        }
        drop(owned);
        if matches.len() != 1 {
            return Err(invalid("Materialize Cases", "Register Exactly One Plugin Containing the Selected Template Type"));
        }
        let (suite_id, template_id) = matches.remove(0);
        self.materialize_selection(suite_id, template_id, options).await
    }
    async fn materialize_selection(
        &self, suite_id: String, template_id: String, options: super::CaseMaterializeOptions,
    ) -> Result<Vec<Case>> {
        let mut parameters = options.parameters.into_iter().collect::<Vec<_>>();
        parameters.sort_by(|left, right| left.0.cmp(&right.0));
        let selection = RegisteredSelection {
            suite_id,
            template_id,
            parameters: parameters
                .into_iter()
                .map(|(key, values)| super::RegisteredSelectionParametersEntry {
                    key,
                    value: Some(super::SelectionValues { values }),
                })
                .collect(),
            ..Default::default()
        };
        let reply = self
            .client
            .resources
            .cases
            .create_with(
                SelectionPlan {
                    selections: vec![selection],
                    ..Default::default()
                },
                false,
                CasesCreateOptions {
                    request_id: Some(mutations::request_id(options.request_id)?),
                    context: self.client.context.clone(),
                },
            )
            .await?;
        reply
            .cases
            .into_iter()
            .map(|case| {
                if case.case_id.is_empty() {
                    return Err(invalid("Materialize Cases", "Return a Case Identity"));
                }
                Ok(Case {
                    client: self.client.clone(),
                    identifier: case.case_id,
                    label: case.metadata.map(|value| value.label).unwrap_or_default(),
                    suite: case.suite_id,
                    template: case.template_id,
                    cycle: String::new(),
                })
            })
            .collect()
    }
    pub async fn get(&self, identifier: &str) -> Result<Case> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .cases
            .get_with(
                identifier,
                "",
                CasesGetOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        let summary = reply.value.and_then(|value| value.summary).ok_or_else(|| invalid("Read Case", "Return Its Summary"))?;
        Case::bind(self.client.clone(), summary, String::new())
    }
}

impl Case {
    fn bind(client: Client, summary: CaseSummary, cycle: String) -> Result<Self> {
        if summary.case_id.is_empty() {
            return Err(invalid("Read Case", "Return a Case Identity"));
        }
        Ok(Self {
            client,
            identifier: summary.case_id,
            label: summary.metadata.map(|metadata| metadata.label).unwrap_or_default(),
            suite: summary.suite_id,
            template: summary.template_id,
            cycle,
        })
    }
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn suite(&self) -> &str {
        &self.suite
    }
    pub fn template(&self) -> &str {
        &self.template
    }
    pub async fn refresh(&mut self) -> Result<()> {
        self.client.ensure_open()?;
        let page = self
            .client
            .resources
            .cases
            .get_with(
                self.identifier(),
                &self.cycle,
                CasesGetOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        let summary = page.value.and_then(|value| value.summary).ok_or_else(|| invalid("Refresh Case", "Return Its Summary"))?;
        let value = Self::bind(self.client.clone(), summary, self.cycle.clone())?;
        self.label = value.label;
        self.suite = value.suite;
        self.template = value.template;
        Ok(())
    }
    pub async fn parameters<T: Message>(&self) -> Result<T> {
        self.client.ensure_open()?;
        let detail = self
            .client
            .resources
            .cases
            .get_with(
                &self.identifier,
                &self.cycle,
                CasesGetOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        let reply = self
            .client
            .resources
            .cases
            .parameters_with(
                &self.identifier,
                &self.cycle,
                CasesParametersOptions {
                    at: detail.resolved_at,
                    context: self.client.context.clone(),
                },
            )
            .await?;
        let values = reply
            .parameters
            .into_iter()
            .map(|parameter| {
                let value = parameter.value.ok_or_else(|| invalid("Read Parameters", "Return Each Parameter Value"))?;
                Ok((parameter.name, value))
            })
            .collect::<Result<HashMap<String, Value>>>()?;
        crate::data::decode(&values)
    }
}

impl Cycles {
    pub async fn list(&self) -> Result<Vec<Cycle>> {
        self.list_with(CyclesQuery::default()).await
    }
    pub async fn list_with(&self, query: CyclesQuery) -> Result<Vec<Cycle>> {
        self.client.ensure_open()?;
        let mut paging = Paging::default();
        let mut values = Vec::new();
        loop {
            let page = self
                .client
                .resources
                .cycles
                .list_with(
                    CycleSelection {
                        phases: query.phases.iter().map(|phase| *phase as i32).collect(),
                        ..Default::default()
                    },
                    CycleFilter {
                        text: query.label.clone(),
                        ..Default::default()
                    },
                    CycleOrder::default(),
                    CyclesListOptions {
                        at: paging.at.clone(),
                        page: Some(PageRequest {
                            page_size: query.page_size,
                            page_token: paging.token.clone(),
                            ..Default::default()
                        }),
                        context: self.client.context.clone(),
                    },
                )
                .await?;
            for value in page.cycles {
                values.push(Cycle::bind(self.client.clone(), value)?);
            }
            if !paging.advance(page.resolved_at, page.next_page_token)? {
                break;
            }
        }
        Ok(values)
    }
    pub async fn get(&self, identifier: &str) -> Result<Cycle> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .cycles
            .get_with(
                identifier,
                CyclesGetOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        Cycle::bind(self.client.clone(), reply.cycle.ok_or_else(|| invalid("Read Cycle", "Return Its Summary"))?)
    }
}

impl Cycle {
    fn bind(client: Client, summary: CycleSummary) -> Result<Self> {
        if summary.cycle_id.is_empty() {
            return Err(invalid("Read Cycle", "Return a Cycle Identity"));
        }
        Ok(Self {
            client,
            identifier: summary.cycle_id,
            label: summary.metadata.map(|metadata| metadata.label).unwrap_or_default(),
            phase: CyclePhase::try_from(summary.phase).map_err(|_| invalid("Read Cycle", "Return a Known Phase"))?,
        })
    }
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
    pub fn label(&self) -> &str {
        &self.label
    }
    pub fn phase(&self) -> CyclePhase {
        self.phase
    }
    pub async fn refresh(&mut self) -> Result<()> {
        let value = self.client.cycles().get(self.identifier()).await?;
        self.label = value.label;
        self.phase = value.phase;
        Ok(())
    }
    pub async fn execution(&self, case: &Case) -> Result<Execution> {
        self.execution_with(case, ExecutionCreateOptions::default()).await
    }
    pub async fn execution_with(&self, case: &Case, options: ExecutionCreateOptions) -> Result<Execution> {
        self.client.ensure_open()?;
        if !Arc::ptr_eq(&self.client.lifetime, &case.client.lifetime) {
            return Err(invalid("Create Execution", "Select a Case From This Client"));
        }
        let request_id = mutations::request_id(options.request_id)?;
        let execution_id = mutations::execution_id(&request_id);
        let reply = self
            .client
            .resources
            .executions
            .create_with(
                &self.identifier,
                vec![ExecutionBinding {
                    case_id: case.identifier.clone(),
                    execution_id,
                }],
                ExecutionsCreateOptions {
                    request_id: Some(request_id),
                    context: self.client.context.clone(),
                },
            )
            .await?;
        if reply.executions.len() != 1 {
            return Err(invalid("Create Execution", "Return Exactly One Bound Execution"));
        }
        let execution = Execution::bind(self.client.clone(), reply.executions.into_iter().next().expect("One Execution"))?;
        if execution.cycle.identifier != self.identifier || execution.case.identifier != case.identifier {
            return Err(invalid("Create Execution", "Preserve the Selected Cycle and Case"));
        }
        Ok(Execution {
            cycle: self.clone(),
            case: case.clone(),
            ..execution
        })
    }
    pub async fn seal(&self) -> Result<()> {
        self.seal_with(CycleSealOptions::default()).await
    }
    pub async fn seal_with(&self, options: CycleSealOptions) -> Result<()> {
        self.client.ensure_open()?;
        let request_id = mutations::request_id(options.request_id)?;
        let reply = settle("cycles.seal", self.client.reconnect_timeout, || async {
            let options = CyclesSealOptions {
                request_id: Some(request_id.clone()),
                context: self.client.context.clone(),
            };
            Ok(self.client.resources.cycles.seal_with(&self.identifier, options).await?)
        })
        .await?;
        if !reply.seal.is_empty() {
            return Ok(());
        }
        let mut reconnect = Reconnect::new("cycles.seal", self.client.reconnect_timeout);
        loop {
            let selection = CycleSelection {
                cycle_ids: vec![self.identifier.clone()],
                ..Default::default()
            };
            let options = CyclesWatchOptions {
                context: self.client.context.clone(),
                ..Default::default()
            };
            let mut watch =
                match self.client.resources.cycles.watch_with(selection, CycleFilter::default(), CycleOrder::default(), options).await {
                    Ok(watch) => watch,
                    Err(status) => {
                        reconnect.reopen(status).await?;
                        continue;
                    }
                };
            loop {
                let frame = match watch.next().await {
                    Ok(Some(frame)) => frame,
                    Ok(None) => return Err(invalid("Seal Cycle", "Reconnect After Observation Ended Before Seal Settlement")),
                    Err(status) => {
                        reconnect.reopen(status).await?;
                        break;
                    }
                };
                reconnect.received();
                if let Some(failure) = frame.resync_required {
                    return Err(failure.into());
                }
                for cycle in frame.cycles.into_iter().filter(|cycle| cycle.cycle_id == self.identifier) {
                    match CyclePhase::try_from(cycle.phase) {
                        Ok(CyclePhase::Sealed) => return Ok(()),
                        Ok(CyclePhase::SealFailed) => {
                            return Err(invalid(
                                "Seal Cycle",
                                &format!("Resolve Its Seal Failure and Retry: {}", cycle.seal_failure.unwrap_or_default()),
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    pub async fn report(&self) -> Result<Vec<u8>> {
        self.client.ensure_open()?;
        let request_id = mutations::request_id(None)?;
        settle("reports.create", self.client.reconnect_timeout, || async {
            let subject = ReportSubject {
                kind: Some(report_subject::Kind::Cycle(self.identifier.clone())),
            };
            let options = ReportsCreateOptions {
                request_id: Some(request_id.clone()),
                context: self.client.context.clone(),
            };
            let reply = self.client.resources.reports.create_with(subject, "", options).await?;
            download(&self.client, reply.file.ok_or_else(|| invalid("Create Report", "Return the Retained Cycle Report"))?).await
        })
        .await
    }

    /// Write the Cycle's report.html and evidence.zip Into the Directory, Creating It When Missing.
    pub async fn save(&self, directory: impl AsRef<Path>) -> Result<(PathBuf, PathBuf)> {
        let directory = directory.as_ref();
        let (report, evidence) = (directory.join("report.html"), directory.join("evidence.zip"));
        fs::create_dir_all(directory).await?;
        fs::write(&report, self.report().await?).await?;
        fs::write(&evidence, self.evidence().await?).await?;
        Ok((report, evidence))
    }

    pub async fn artifact(&self, name: &str, data: Vec<u8>, mime: &str) -> Result<ArtifactMetadata> {
        self.artifact_with(name, data, mime, ArtifactCreateOptions::default()).await
    }
    pub async fn artifact_with(&self, name: &str, data: Vec<u8>, mime: &str, options: ArtifactCreateOptions) -> Result<ArtifactMetadata> {
        artifact(
            &self.client,
            ArtifactScope {
                cycle_id: Some(self.identifier.clone()),
                ..Default::default()
            },
            name,
            data,
            mime,
            options,
        )
        .await
    }
    pub async fn evidence(&self) -> Result<Vec<u8>> {
        archive(&self.client, evidence_subject::Kind::Cycle(self.identifier.clone())).await
    }
    pub async fn note(&self, text: impl Into<String>) -> Result<OperatorNote> {
        self.note_with(text, NoteCreateOptions::default()).await
    }
    pub async fn note_with(&self, text: impl Into<String>, options: NoteCreateOptions) -> Result<OperatorNote> {
        note(&self.client, &self.identifier, None, text.into(), options).await
    }
}

impl Executions {
    pub async fn list(&self) -> Result<Vec<Execution>> {
        self.list_with(ExecutionsQuery::default()).await
    }
    pub async fn list_with(&self, query: ExecutionsQuery) -> Result<Vec<Execution>> {
        self.client.ensure_open()?;
        let mut paging = Paging::default();
        let mut values = Vec::new();
        loop {
            let page = self
                .client
                .resources
                .executions
                .list_with(
                    &query.cycle,
                    ExecutionSelection {
                        template_ids: query.templates.clone(),
                        statuses: query.states.iter().map(|state| *state as i32).collect(),
                        ..Default::default()
                    },
                    ExecutionFilter::default(),
                    ExecutionOrder::default(),
                    ExecutionsListOptions {
                        at: paging.at.clone(),
                        page: Some(PageRequest {
                            page_size: query.page_size,
                            page_token: paging.token.clone(),
                            ..Default::default()
                        }),
                        context: self.client.context.clone(),
                    },
                )
                .await?;
            for value in page.executions {
                values.push(Execution::bind(self.client.clone(), value)?);
            }
            if !paging.advance(page.resolved_at, page.next_page_token)? {
                break;
            }
        }
        Ok(values)
    }
    pub async fn get(&self, identifier: &str) -> Result<Execution> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .executions
            .get_with(
                identifier,
                ExecutionsGetOptions {
                    context: self.client.context.clone(),
                    ..Default::default()
                },
            )
            .await?;
        Execution::bind(self.client.clone(), reply.execution.ok_or_else(|| invalid("Read Execution", "Return Its Detail"))?)
    }
}

impl Execution {
    pub(super) fn bind(client: Client, detail: ExecutionDetail) -> Result<Self> {
        let summary = detail.summary.ok_or_else(|| invalid("Read Execution", "Return Its Summary"))?;
        if summary.execution_id.is_empty() || detail.cycle_id.is_empty() || summary.case_id.is_empty() {
            return Err(invalid("Read Execution", "Return Its Complete Execution, Cycle and Case Binding"));
        }
        let cycle = Cycle {
            client: client.clone(),
            identifier: detail.cycle_id.clone(),
            label: String::new(),
            phase: CyclePhase::Unspecified,
        };
        let case = Case {
            client: client.clone(),
            identifier: summary.case_id,
            label: String::new(),
            suite: detail.admitted_suite.map(|metadata| metadata.identifier).unwrap_or_default(),
            template: detail.admitted_template.map(|metadata| metadata.identifier).unwrap_or_default(),
            cycle: detail.cycle_id,
        };
        Ok(Self {
            client,
            identifier: summary.execution_id,
            cycle,
            case,
            reactions: Arc::default(),
        })
    }
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
    pub(super) async fn detail(&self) -> Result<ExecutionDetail> {
        self.client.ensure_open()?;
        let options = ExecutionsGetOptions {
            context: self.client.context.clone(),
            ..Default::default()
        };
        let reply = self.client.resources.executions.get_with(self.identifier(), options).await?;
        reply.execution.ok_or_else(|| invalid("Read Execution", "Return Its Detail"))
    }
    pub async fn refresh(&self) -> Result<()> {
        let value = self.client.executions().get(self.identifier()).await?;
        if value.cycle.identifier != self.cycle.identifier || value.case.identifier != self.case.identifier {
            return Err(invalid("Refresh Execution", "Preserve Its Cycle and Case"));
        }
        Ok(())
    }
    fn observe(&self, detail: Option<ExecutionDetail>) -> Result<()> {
        let observed = Self::bind(self.client.clone(), detail.ok_or_else(|| invalid("Observe Execution", "Return Its Detail"))?)?;
        if self.identifier != observed.identifier
            || self.cycle.identifier != observed.cycle.identifier
            || self.case.identifier != observed.case.identifier
        {
            return Err(invalid("Observe Execution", "Preserve Its Identity, Cycle and Case"));
        }
        Ok(())
    }
    pub async fn start(&self) -> Result<()> {
        self.start_with(ExecutionStartOptions::default()).await
    }
    pub async fn start_with(&self, options: ExecutionStartOptions) -> Result<()> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .executions
            .start_with(
                &self.identifier,
                ExecutionMode::Automatic,
                ExecutionsStartOptions {
                    request_id: Some(mutations::request_id(options.request_id)?),
                    context: self.client.context.clone(),
                },
            )
            .await?;
        self.observe(reply.execution)
    }

    /// Progress Until the Execution Is Sealed; Registered Handlers Start With the First Poll.
    pub fn watch(&self) -> ProgressStream {
        ProgressStream::new(self, false)
    }

    /// Start, Then Watch; While Polled, the First Ctrl+C or Ctrl+Break Requests Stop Once and the Second Ends the Stream.
    pub fn run(&self) -> ProgressStream {
        ProgressStream::new(self, true)
    }

    pub async fn stop(&self) -> Result<()> {
        self.stop_with(ExecutionStopOptions::default()).await
    }
    pub async fn stop_with(&self, options: ExecutionStopOptions) -> Result<()> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .executions
            .stop_with(
                &self.identifier,
                ExecutionsStopOptions {
                    request_id: Some(mutations::request_id(options.request_id)?),
                    context: self.client.context.clone(),
                },
            )
            .await?;
        self.observe(reply.execution)
    }
    pub async fn cancel(&self) -> Result<()> {
        self.cancel_with(ExecutionCancelOptions::default()).await
    }
    pub async fn cancel_with(&self, options: ExecutionCancelOptions) -> Result<()> {
        self.client.ensure_open()?;
        let reply = self
            .client
            .resources
            .executions
            .cancel_with(
                &self.identifier,
                ExecutionsCancelOptions {
                    request_id: Some(mutations::request_id(options.request_id)?),
                    context: self.client.context.clone(),
                },
            )
            .await?;
        self.observe(reply.execution)
    }
    pub async fn seal(&self) -> Result<Outcome> {
        self.seal_with(ExecutionSealOptions::default()).await
    }

    /// The Sealed Outcome, Returned Once Every Handler Handled Every Row the Sealed Execution Holds.
    ///
    /// After a Broken Follow, Stopped Handlers or Handlers Idle for a Whole `reconnect_timeout`, Not Every Row Was Handled:
    /// seal() Logs the Failure Count and the First Failure Once and Still Returns the Outcome.
    pub async fn seal_with(&self, options: ExecutionSealOptions) -> Result<Outcome> {
        self.client.ensure_open()?;
        let request_id = mutations::request_id(options.request_id)?;
        let reply = settle("executions.seal", self.client.reconnect_timeout, || async {
            let options = ExecutionsSealOptions {
                request_id: Some(request_id.clone()),
                context: self.client.context.clone(),
            };
            Ok(self.client.resources.executions.seal_with(&self.identifier, options).await?)
        })
        .await?;
        let outcome = Outcome::decode(reply.outcome.ok_or_else(|| invalid("Seal Execution", "Return a Stable Outcome"))?)?;
        self.reactions.settle(self).await;
        Ok(outcome)
    }

    pub async fn artifact(&self, name: &str, data: Vec<u8>, mime: &str) -> Result<ArtifactMetadata> {
        self.artifact_with(name, data, mime, ArtifactCreateOptions::default()).await
    }
    pub async fn artifact_with(&self, name: &str, data: Vec<u8>, mime: &str, options: ArtifactCreateOptions) -> Result<ArtifactMetadata> {
        artifact(
            &self.client,
            ArtifactScope {
                execution_id: Some(self.identifier.clone()),
                ..Default::default()
            },
            name,
            data,
            mime,
            options,
        )
        .await
    }
    pub async fn evidence(&self) -> Result<Vec<u8>> {
        archive(&self.client, evidence_subject::Kind::Execution(self.identifier.clone())).await
    }
    pub async fn note(&self, text: impl Into<String>) -> Result<OperatorNote> {
        self.note_with(text, NoteCreateOptions::default()).await
    }
    pub async fn note_with(&self, text: impl Into<String>, options: NoteCreateOptions) -> Result<OperatorNote> {
        note(&self.client, self.cycle.identifier(), Some(self.identifier()), text.into(), options).await
    }
}

impl Outcome {
    fn decode(value: ExecutionOutcome) -> Result<Self> {
        let (status, attribution, reason, termination, importer) = match value.attribution {
            Some(execution_outcome::Attribution::NotEvaluated(value)) => {
                (ResultStatus::Pending, Attribution::NotEvaluated, value.reason, Some(termination(value.termination)?), None)
            }
            Some(execution_outcome::Attribution::Evaluated(value)) => {
                (result_status(value.status)?, Attribution::Evaluated, value.reason, None, None)
            }
            Some(execution_outcome::Attribution::Declared(value)) => {
                (result_status(value.status)?, Attribution::Declared, value.reason, None, Some(value.importer))
            }
            None => return Err(invalid("Seal Execution", "Return a Stable Attributed Outcome")),
        };
        Ok(Self {
            status,
            attribution,
            reason,
            termination,
            importer,
        })
    }
}

impl ProgressStream {
    fn new(execution: &Execution, start: bool) -> Self {
        Self {
            execution: execution.clone(),
            start,
            watch: None,
            sealed: false,
            last: None,
            reconnect: Reconnect::new("executions.progress.watch", execution.client.reconnect_timeout),
            interrupt: if start { Interrupt::Listening } else { Interrupt::Ignored },
        }
    }

    pub async fn next(&mut self) -> Result<Option<Progress>> {
        loop {
            if self.sealed {
                return Ok(None);
            }
            self.execution.client.ensure_open()?;
            if self.start {
                self.execution.start().await?;
                self.start = false;
            }
            self.execution.reactions.start(&self.execution);
            let Some(watch) = self.watch.as_mut() else {
                let options = ExecutionsProgressWatchOptions {
                    context: self.execution.client.context.clone(),
                    ..Default::default()
                };
                match self.execution.client.resources.executions.progress.watch_with(self.execution.identifier(), options).await {
                    Ok(watch) => self.watch = Some(watch),
                    Err(status) => self.reconnect.reopen(status).await?,
                }
                continue;
            };
            // The Interrupt Listeners Exist Only While This Poll Waits for a Frame.
            let frame = match self.interrupt {
                Interrupt::Ignored => watch.next().await,
                _ => tokio::select! {
                    frame = watch.next() => frame,
                    interrupt = interruption() => {
                        self.interrupted(interrupt).await?;
                        continue;
                    }
                },
            };
            let frame = match frame {
                Ok(Some(frame)) => frame,
                Ok(None) => return Err(invalid("Watch Execution", "Reconnect After Observation Ended Without Sealed State")),
                Err(status) => {
                    self.watch = None;
                    self.reconnect.reopen(status).await?;
                    continue;
                }
            };
            self.reconnect.received();
            let value = frame.value.unwrap_or_default();
            let progress = Progress {
                phase: frame.phase,
                completed: value.completed,
                total: value.total,
                label: value.label,
                sealed: frame.sealed,
            };
            self.sealed = frame.sealed;
            if self.sealed {
                self.watch = None;
            }
            // A Reopened Watch Replays the Current Progress First.
            if self.last.as_ref() != Some(&progress) {
                self.last = Some(progress.clone());
                return Ok(Some(progress));
            }
        }
    }

    async fn interrupted(&mut self, interrupt: io::Result<()>) -> Result<()> {
        if interrupt.is_err() {
            self.interrupt = Interrupt::Ignored;
            return Ok(());
        }
        if self.interrupt == Interrupt::Stopping {
            return Err(Failure {
                classification: Classification::Cancelled as i32,
                code: "interrupted".into(),
                message: "A Second Ctrl+C or Ctrl+Break Interrupted the Run".into(),
                action: "Inspect the Execution; Its Stop Was Requested".into(),
                operation: "executions.run".into(),
                ..Default::default()
            }
            .into());
        }
        self.interrupt = Interrupt::Stopping;
        if let Err(error) = self.execution.stop().await {
            reactions::log(&format!("Execution {}: Stop on Interrupt Failed: {error}", self.execution.identifier()));
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

// Ctrl+C, and Ctrl+Break on Windows.
async fn interruption() -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut ctrl_break = signal::windows::ctrl_break()?;
        tokio::select! {
            interrupt = signal::ctrl_c() => interrupt,
            received = ctrl_break.recv() => received.ok_or_else(|| io::Error::other("Ctrl+Break Listener Closed")),
        }
    }
    #[cfg(not(windows))]
    signal::ctrl_c().await
}

fn result_status(value: i32) -> Result<ResultStatus> {
    match ResultStatus::try_from(value) {
        Ok(ResultStatus::Unspecified) | Err(_) => Err(invalid("Seal Execution", "Return a Known Result Status")),
        Ok(value) => Ok(value),
    }
}

fn termination(value: i32) -> Result<Termination> {
    match Termination::try_from(value) {
        Ok(Termination::Unspecified) | Err(_) => Err(invalid("Seal Execution", "Return a Known Termination")),
        Ok(value) => Ok(value),
    }
}

fn invalid(action: &str, correction: &str) -> Error {
    Error::Invalid(format!("{action}: {correction}"))
}

async fn note(client: &Client, cycle: &str, execution: Option<&str>, text: String, options: NoteCreateOptions) -> Result<OperatorNote> {
    client.ensure_open()?;
    let owner = match execution {
        Some(execution) => annotation_owner_owner::Kind::Execution(ExecutionNoteOwner {
            cycle_id: cycle.into(),
            execution_id: execution.into(),
        }),
        None => annotation_owner_owner::Kind::CycleId(cycle.into()),
    };
    let reply = client
        .resources
        .evidence
        .notes
        .create_with(
            AnnotationOwner {
                owner: Some(AnnotationOwnerOwner { kind: Some(owner) }),
            },
            NoteWritable { message: text },
            EvidenceNotesCreateOptions {
                request_id: Some(mutations::request_id(options.request_id)?),
                context: client.context.clone(),
            },
        )
        .await?;
    reply.note.ok_or_else(|| invalid("Create Note", "Return Its Acknowledged Value"))
}

async fn artifact(
    client: &Client, scope: ArtifactScope, name: &str, data: Vec<u8>, mime: &str, options: ArtifactCreateOptions,
) -> Result<ArtifactMetadata> {
    client.ensure_open()?;
    let request_id = mutations::request_id(options.request_id)?;
    let file = client.resources.files.upload_bytes(data, client.context.clone(), &request_id).await?;
    let reply = client
        .resources
        .content
        .artifacts
        .create_with(
            file,
            name,
            mime,
            ContentArtifactsCreateOptions {
                request_id: Some(format!("{request_id}/attach")),
                scope: Some(scope),
                context: client.context.clone(),
                ..Default::default()
            },
        )
        .await?;
    reply.artifact.ok_or_else(|| invalid("Publish Artifact", "Return Its Acknowledged Value"))
}

async fn archive(client: &Client, subject: evidence_subject::Kind) -> Result<Vec<u8>> {
    client.ensure_open()?;
    settle("evidence.archive", client.reconnect_timeout, || async {
        let options = EvidenceArchiveOptions {
            context: client.context.clone(),
            ..Default::default()
        };
        let reply = client.resources.evidence.archive_with(EvidenceSubject { kind: Some(subject.clone()) }, options).await?;
        download(client, reply.file.ok_or_else(|| invalid("Read Evidence", "Return a Retained Archive"))?).await
    })
    .await
}

async fn download(client: &Client, reference: FileReference) -> Result<Vec<u8>> {
    let meta = client
        .resources
        .files
        .get_with(
            reference.clone(),
            FilesGetOptions {
                context: client.context.clone(),
                ..Default::default()
            },
        )
        .await?;
    if meta.file.as_ref() != Some(&reference) || meta.chunk_bytes == 0 || meta.chunk_bytes >= meta.message_bytes {
        return Err(invalid("Read File", "Return Stable Content and Valid Transfer Limits"));
    }
    let mut data = Vec::new();
    let mut digest = Sha256::new();
    while (data.len() as u64) < reference.length {
        let reply = client
            .resources
            .files
            .read_with(
                reference.clone(),
                data.len() as u64,
                meta.chunk_bytes.min(reference.length - data.len() as u64),
                FilesReadOptions {
                    at: meta.resolved_at.clone(),
                    context: client.context.clone(),
                },
            )
            .await?;
        if reply.resolved_at != meta.resolved_at
            || reply.total_length != reference.length
            || reply.sha256 != reference.sha256
            || reply.data.is_empty()
            || reply.data.len() as u64 > meta.chunk_bytes
            || reply.data.len() as u64 > reference.length - data.len() as u64
        {
            return Err(invalid("Read File", "Preserve Its Retained Cut, Length, Digest and Bounded Ranges"));
        }
        digest.update(&reply.data);
        data.extend(reply.data);
    }
    if digest.finalize().as_slice() != reference.sha256 {
        return Err(invalid("Read File", "Return Bytes Matching Their SHA-256"));
    }
    Ok(data)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{Attribution, Outcome};
    use crate::Termination;
    use crate::client::{DeclaredOutcome, EvaluatedOutcome, ExecutionOutcome, ResultStatus, UnevaluatedOutcome, execution_outcome};

    #[test]
    fn stable_outcomes_preserve_attribution_and_refuse_unknown_values() {
        let evaluated = Outcome::decode(ExecutionOutcome {
            attribution: Some(execution_outcome::Attribution::Evaluated(EvaluatedOutcome {
                status: ResultStatus::Passed as i32,
                reason: "Accepted Evidence".into(),
            })),
        })
        .unwrap();
        assert_eq!(evaluated.status, ResultStatus::Passed);
        assert_eq!(evaluated.attribution, Attribution::Evaluated);
        assert_eq!(evaluated.termination, None);
        let declared = Outcome::decode(ExecutionOutcome {
            attribution: Some(execution_outcome::Attribution::Declared(DeclaredOutcome {
                status: ResultStatus::Failed as i32,
                reason: "External Result".into(),
                importer: "fixture".into(),
            })),
        })
        .unwrap();
        assert_eq!(declared.attribution, Attribution::Declared);
        assert_eq!(declared.importer.as_deref(), Some("fixture"));
        let unfinished = Outcome::decode(ExecutionOutcome {
            attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome {
                termination: Termination::Cancelled as i32,
                reason: "Operator Cancelled".into(),
            })),
        })
        .unwrap();
        assert_eq!(unfinished.status, ResultStatus::Pending);
        assert_eq!(unfinished.termination, Some(Termination::Cancelled));
        assert!(Outcome::decode(ExecutionOutcome::default()).is_err());
        for status in [0, -1, 999] {
            assert!(
                Outcome::decode(ExecutionOutcome {
                    attribution: Some(execution_outcome::Attribution::Evaluated(EvaluatedOutcome { status, reason: String::new() }))
                })
                .is_err()
            );
            assert!(
                Outcome::decode(ExecutionOutcome {
                    attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome {
                        termination: status,
                        reason: String::new()
                    }))
                })
                .is_err()
            );
        }
    }
}
