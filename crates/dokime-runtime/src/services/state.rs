/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client gRPC Services

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::borrow::Cow;
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

// Third Party Imports
use async_trait::async_trait;
use harmos_operations::plugins::List;
use harmos_protocol::host::PluginEntry;
use harmos_protocol::host::PluginState;
use harmos_protocol::host::PluginsListRequest;
use harmos_protocol::model::Receipt;
use harmos_protocol::model::Visibility;
use harmos_runtime::operations::OperationManager;
use harmos_runtime::services::status::Status;
use prost::Message;
use tokio::sync::watch;

// Local Imports
use crate::Host;
use dokime_operations::host::HostIdentity;
use dokime_operations::{
    Error, Result,
    host::{self, Progress, RunAction, StartedCycle},
};
use dokime_protocol::host::AppearanceSnapshot;
use dokime_protocol::host::BootstrapPaths;
use dokime_protocol::host::ExecutionControls;
use dokime_protocol::host::ExecutionMode;
use dokime_protocol::host::PromptsCreateRequest;
use dokime_protocol::host::PromptsCreateResponse;
use dokime_protocol::host::executions::CommandsCreateRequest;
use dokime_protocol::host::executions::ExecutionCommandReceipt;
use dokime_protocol::model::Origin;
use dokime_protocol::model::PluginRun;
use dokime_protocol::model::Suites;
use dokime_protocol::model::Value;
use dokime_protocol::model::origin::Kind;
use dokime_protocol::plugin::{TestCasesMaterializeRequest, TestCasesMaterializeResponse};
use dokime_storage::Store;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(super) struct State {
    pub host: Host,
    pub operations: OperationManager,
    pub catalogs: Arc<RwLock<Vec<PluginEntry>>>,
    pub status: Arc<Status>,
    pub root: PathBuf,
    pub identity: HostIdentity,
    pub appearance: AppearanceSnapshot,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

#[async_trait]
impl host::Host for State {
    fn store(&self) -> Store {
        self.host.store.clone()
    }
    fn changes(&self) -> watch::Receiver<u64> {
        self.host.changes()
    }
    fn shutting_down(&self) -> bool {
        self.host.is_shutting_down()
    }
    fn running(&self) -> bool {
        self.host.executions.running()
    }
    fn signal_change(&self) {
        self.host.signal_change();
    }
    fn spawn_work(&self, work: Pin<Box<dyn Future<Output = ()> + Send>>) -> Result<()> {
        self.host.executions.spawn(work).map_err(convert)
    }
    async fn start_existing(&self, execution: &str, mode: ExecutionMode, operator: &str) -> Result<StartedCycle> {
        let cycle = self.host.start_execution_mode(execution, mode, operator).await.map_err(convert)?;
        Ok(StartedCycle {
            identifier: cycle.identifier,
            executions: cycle.executions,
        })
    }
    fn control_execution(&self, execution: &str, action: RunAction) -> Result<()> {
        match action {
            RunAction::Pause => self.host.pause_execution(execution, true),
            RunAction::Resume => self.host.pause_execution(execution, false),
            RunAction::Stop => self.host.stop_execution(execution),
        }
        .map_err(|error| Error::Precondition(error.to_string()))?;
        self.host.signal_change();
        Ok(())
    }
    async fn submit_command(&self, request: CommandsCreateRequest) -> Result<ExecutionCommandReceipt> {
        self.host.submit_execution_command(request).await.map_err(|error| Error::Precondition(error.to_string()))
    }
    fn now_ns(&self) -> i64 {
        self.host.now_ns()
    }
    fn register_sensitive(&self, value: &str) -> Result<()> {
        self.status.redaction.register(value.to_owned()).map_err(|error| Error::Unavailable(format!("Register Secret Redaction: {error}")))
    }
    fn bootstrap_paths(&self) -> BootstrapPaths {
        let root = self.root.to_string_lossy().into_owned();
        BootstrapPaths {
            application: root,
            storage: self.root.join(dokime_storage::EVIDENCE).to_string_lossy().into_owned(),
            plugins: self.root.join(crate::host::plugin_folder::FOLDER).to_string_lossy().into_owned(),
            logs: self.root.join(crate::layout::LOGS).to_string_lossy().into_owned(),
        }
    }
    fn credential_namespace(&self) -> dokime_operations::host::credentials::CredentialNamespace {
        self.host.settings.credentials.clone()
    }
    fn identity(&self) -> HostIdentity {
        self.identity.clone()
    }
    fn controls(&self, execution: &str) -> Result<ExecutionControls> {
        self.host.execution_controls(execution).map_err(convert)
    }
    fn report_template(&self) -> Cow<'static, [u8]> {
        macro_rules! template {
            () => {
                concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/generated/report/report.html")
            };
        }
        // Debug Runtimes Read the Template the Development Watcher Rewrites, So Renderer Edits Need No Rebuild.
        #[cfg(debug_assertions)]
        if let Ok(bytes) = std::fs::read(template!()) {
            return Cow::Owned(bytes);
        }
        Cow::Borrowed(include_bytes!(template!()))
    }
    fn appearance(&self) -> AppearanceSnapshot {
        self.appearance.clone()
    }
    async fn plugins(&self) -> Result<Vec<PluginEntry>> {
        let reply = self
            .operations
            .call_protobuf::<List>(PluginsListRequest { at: None })
            .await
            .map_err(|source| Error::Unavailable(format!("List Plugins: {source}")))?;
        *crate::host::lock(&self.host.plugins).map_err(convert)? =
            reply.entries.iter().map(|entry| (entry.name.clone(), entry.clone())).collect();
        *self.catalogs.write().map_err(|source| Error::Unavailable(format!("List Plugins: {source}")))? = reply.entries.clone();
        Ok(reply.entries)
    }
    async fn record_plugin(&self, edit: host::PluginEdit) -> Result<()> {
        self.host.record_plugin(edit).map_err(convert)
    }
    fn require_plugin_install(&self) -> Result<()> {
        self.host.policy.require_plugin_install()
    }
    async fn install_bundle(&self, staged: std::path::PathBuf, name: &str, enabled: bool) -> Result<PluginEntry> {
        self.host.install_bundle(&staged, name, enabled).await.map_err(convert)
    }
    fn plugin_admission_failures(&self) -> Result<Vec<(String, String)>> {
        Ok(crate::host::lock(&self.host.plugin_admission_failures).map_err(convert)?.clone())
    }
    async fn refresh_plugin_states(&self) -> Result<()> {
        self.plugins().await?;
        Ok(())
    }
    fn cached_suite_count(&self) -> Result<usize> {
        let plugins = self.catalogs.read().map_err(|source| Error::Unavailable(format!("Read Suites: {source}")))?;
        Ok(host::catalog_inventory::suites(&plugins)?.len())
    }
    async fn materialize(&self, plugin: &str, template: &str, parameters: HashMap<String, Value>) -> Result<Origin> {
        let entries = self.plugins().await?;
        let entry = entries
            .iter()
            .find(|entry| entry.name == plugin)
            .ok_or_else(|| Error::Precondition("Materialize Test Case: Install or Enable Its Plugin".into()))?;
        if entry.state != PluginState::Ready as i32 {
            let label = dokime_protocol::model::plugin_label(entry);
            return Err(Error::Precondition(format!("Materialize Test Case: Wait for {label} to Become Ready")));
        }
        let description =
            entry.description.as_ref().ok_or_else(|| Error::Precondition("Materialize Test Case: Discover the Plugin".into()))?;
        let catalog = description
            .declarations
            .as_ref()
            .ok_or_else(|| Error::Precondition("Materialize Test Case: Discover Its Declarations".into()))?;
        let section = catalog
            .sections
            .iter()
            .find(|section| section.r#type == "dokime.model.v1.Suites")
            .ok_or_else(|| Error::Precondition("Materialize Test Case: Declare Its Suite".into()))?;
        let suites = Suites::decode(section.payload.as_slice())?;
        let definition = suites
            .suites
            .iter()
            .flat_map(|suite| &suite.templates)
            .find(|candidate| candidate.metadata.as_ref().is_some_and(|metadata| metadata.identifier == template))
            .ok_or_else(|| Error::NotFound("Materialize Test Case: Select a Declared Template".into()))?;
        let action = definition.materialize.clone();
        let payload = self
            .operations
            .call_encoded(
                &action,
                TestCasesMaterializeRequest {
                    template: template.into(),
                    parameters: parameters.clone(),
                }
                .encode_to_vec(),
            )
            .await
            .map_err(|source| Error::Native { action: "Materialize Test Case", source })?;
        let response = TestCasesMaterializeResponse::decode(payload.as_slice())?;
        let test_case = response.test_case.ok_or_else(|| Error::Precondition("Materialize Test Case: Return the Frozen Case".into()))?;
        if test_case.parameters != parameters {
            return Err(Error::Invalid("Materialize Test Case: Preserve the Resolved Parameters".into()));
        }
        for operation in
            test_case.steps.iter().map(|step| &step.operation).chain(test_case.criteria.iter().map(|criterion| &criterion.operation))
        {
            if !catalog.operations.iter().any(|contract| &contract.id == operation && contract.visibility == Visibility::Protected as i32) {
                tracing::warn!(plugin, template, %operation, "Materialize Test Case: Operation Not Declared as Protected");
                return Err(Error::Invalid("Materialize Test Case: Declare Its Step and Criterion Operations as Protected".into()));
            }
        }
        let run = PluginRun {
            test_case: Some(test_case),
            plugin: entry.name.clone(),
            template: template.into(),
            digest: catalog.digest.clone(),
            started_at: description.started_at,
        };
        run.validate().map_err(Error::Invalid)?;
        Ok(Origin { kind: Some(Kind::PluginRun(run)) })
    }
    fn progress(&self, execution: &str) -> Result<watch::Receiver<Progress>> {
        self.host.executions.progress(execution).map_err(convert)
    }
    fn pending(&self) -> Result<Vec<(String, PromptsCreateRequest)>> {
        self.host.pending_prompts().map_err(convert)
    }
    fn answer(&self, execution: &str, answer: PromptsCreateResponse) -> Result<()> {
        self.host.answer(execution, answer).map_err(convert)
    }
    async fn record_answer(&self, execution: &str, request_id: &str, fingerprint: &[u8], answer: PromptsCreateResponse) -> Result<Receipt> {
        self.host.record_answer(execution, request_id, fingerprint, answer).await.map_err(convert)
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn convert(error: crate::Error) -> Error {
    Error::Invalid(error.to_string())
}

/* === Tests === */
