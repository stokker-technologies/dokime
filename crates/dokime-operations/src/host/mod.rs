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

pub mod backend;
pub mod cases;
pub mod catalog_inventory;
pub mod content;
pub mod credentials;
pub mod cycles;
pub mod documents;
pub mod evidence;
pub mod execution_state;
pub mod executions;
pub mod files;
pub(crate) mod follow;
pub mod paging;
pub mod planning;
pub mod plots;
pub mod plugins {
    pub mod pages;
    pub mod secrets;
}
pub mod projection;
pub mod prompt_definitions;
pub mod prompts;
pub mod record_schemas;
pub mod reports;
pub mod secrets;
pub mod settings;
pub mod storage;
pub mod stream_schemas;
pub mod suites;
pub mod sync;
pub mod views;

/* === Re-Exports === */

pub use secrets::store::{register_redactions, remove_root_secrets};

/* === Imports === */

// Standard Library Imports
use std::{collections::HashMap, future::Future, pin::Pin, result, sync::Arc, time::Duration};

// Third Party Imports
use async_trait::async_trait;
use harmos_protocol::host::PluginEntry;
use harmos_protocol::model;
use harmos_protocol::model::Receipt;
use harmos_runtime::operations::{NativeOperation, OperationManager};
use prost::Message;
use prost_types::Timestamp;
use tokio::sync::Mutex;
use tokio::sync::oneshot;
use tokio::sync::watch;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Code, Status};

// Local Imports
use crate::{Error, Result};
use dokime_protocol::host::BootstrapPaths;
use dokime_protocol::host::DocumentScope;
use dokime_protocol::host::ExecutionControls;
use dokime_protocol::host::ExecutionMode;
use dokime_protocol::host::HostBuild;
use dokime_protocol::host::PromptsCreateRequest;
use dokime_protocol::host::PromptsCreateResponse;
use dokime_protocol::host::executions::CommandsCreateRequest;
use dokime_protocol::host::executions::ExecutionCommandReceipt;
use dokime_protocol::model::{Document, Origin, Suite, Value};
use dokime_storage::ExecutionCut;
use dokime_storage::Store;

/* === Constants === */

const DEFAULT_PAGE_ITEMS: usize = 50;
const MAX_PAGE_ITEMS: usize = 500;

/* === Macros === */

/* === Type Aliases === */

pub type Output<T> = ReceiverStream<result::Result<T, Status>>;

/* === Structs === */

#[derive(Clone, serde::Deserialize)]
pub struct ClientSettings {
    pub read_timeout: Duration,
    pub mutation_timeout: Duration,
    pub watch_timeout: Duration,
    pub max_cases: usize,
    pub page_items: usize,
    pub message_bytes: usize,
    pub stream_buffer: usize,
}
/// Admits One Holder per Key at a Time; Different Keys Proceed Together.
#[derive(Default)]
pub struct Admissions(std::sync::Mutex<HashMap<String, std::sync::Weak<Mutex<()>>>>);

impl Admissions {
    pub async fn admit(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut held = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            held.retain(|_, lock| lock.strong_count() > 0);
            match held.get(key).and_then(std::sync::Weak::upgrade) {
                Some(lock) => lock,
                None => {
                    let lock = Arc::new(Mutex::new(()));
                    held.insert(key.into(), Arc::downgrade(&lock));
                    lock
                }
            }
        };
        lock.lock_owned().await
    }
}

#[derive(Clone)]
pub struct Context {
    pub administration: Arc<Mutex<()>>,
    /// Admits One Plugin Edit or Plugins Folder Scan at a Time, So the Folder and the Live Entries Agree.
    pub plugin_folder: Arc<Mutex<()>>,
    /// Admits One Frozen Report Render per Execution, So a Download Joins the Seal's While Other Executions Render.
    pub reports: Arc<Admissions>,
    /// Admits One Evidence Archive Build per Execution, So an Export Joins the Seal's While Other Executions Build.
    pub archives: Arc<Admissions>,
    /// Serialize Input Retention and Deletion by Digest.
    pub inputs: Arc<Admissions>,
    /// Admits One Execution Import at a Time, So a Failed Import Discards Only Its Own Partial Copy.
    pub imports: Arc<Mutex<()>>,
    /// The Uploads Each Execution's Plugin Opened, So Plugins Reach Only Their Own.
    pub uploads: Arc<files::uploads::Owners>,
    pub sync: Arc<sync::Shared>,
    pub host: Arc<dyn Host>,
    pub settings: ClientSettings,
    pub operations: OperationManager,
    pub caller: Option<crate::Resources>,
    pub captures: Arc<files::captures::Captures>,
    pub follows: Arc<files::follows::Follows>,
    pub views: Arc<views::Retained>,
    pub artifacts: Arc<content::Catalog>,
    /// Default Traceability Facts, Read Once per Host and per Plugin Start.
    pub traceability: Arc<evidence::traceability::defaults::Defaults>,
}
#[derive(Clone, Debug)]
pub struct Progress {
    pub revision: u64,
    pub phase: String,
    pub sealed: bool,
    pub failure: Option<String>,
}
#[derive(Clone)]
pub struct HostIdentity {
    pub backend_id: String,
    pub epoch: String,
    pub build: HostBuild,
    pub target: String,
    pub started_at: Option<Timestamp>,
    pub display_name: String,
}
pub struct StartedCycle {
    pub identifier: String,
    pub executions: Vec<String>,
}

/* === Enums === */

pub enum RunAction {
    Pause,
    Resume,
    Stop,
}

/// One Applied Plugin Edit the Host Root Keeps.
pub enum PluginEdit {
    /// A Plugin Served Elsewhere Runs Under `name`; Only an Address the Host Should Reconnect to After a Restart Is Kept.
    Remote {
        name: String,
        address: Option<String>,
        enabled: bool,
    },
    Enabled {
        name: String,
        enabled: bool,
    },
    Settings {
        name: String,
        values: harmos_protocol::model::SettingValues,
    },
    Removed {
        name: String,
    },
}

/* === Traits === */

#[async_trait]
pub trait Host: Send + Sync {
    fn store(&self) -> Store;
    fn changes(&self) -> watch::Receiver<u64>;
    fn shutting_down(&self) -> bool;
    /// Whether Any Execution Is Admitted Here and Not Yet Sealed.
    fn running(&self) -> bool;
    fn signal_change(&self);
    fn spawn_work(&self, work: Pin<Box<dyn Future<Output = ()> + Send>>) -> Result<()>;
    async fn start_existing(&self, execution: &str, mode: ExecutionMode, operator: &str) -> Result<StartedCycle>;
    fn control_execution(&self, execution: &str, action: RunAction) -> Result<()>;
    async fn submit_command(&self, request: CommandsCreateRequest) -> Result<ExecutionCommandReceipt>;
    fn now_ns(&self) -> i64;
    fn identity(&self) -> HostIdentity;
    fn credential_namespace(&self) -> credentials::CredentialNamespace;
    fn bootstrap_paths(&self) -> BootstrapPaths;
    fn register_sensitive(&self, value: &str) -> Result<()>;
    fn controls(&self, execution: &str) -> Result<ExecutionControls>;
    fn current_document(&self, scope: &DocumentScope, identifier: &str) -> Result<(Document, ExecutionCut)>;
    fn report_template(&self) -> std::borrow::Cow<'static, [u8]>;
    /// The Appearance the Host Resolved From Its Installation When It Opened.
    fn appearance(&self) -> dokime_protocol::host::AppearanceSnapshot;
    async fn plugins(&self) -> Result<Vec<PluginEntry>>;
    /// Keep an Applied Plugin Edit in the Host Root, So the Plugin List Survives Restarts and Evidence Resets.
    ///
    /// The caller holds [`Context::plugin_folder`] across the edit and this call.
    async fn record_plugin(&self, edit: PluginEdit) -> Result<()>;
    fn require_plugin_install(&self) -> Result<()>;
    /// Install or Upgrade a Bundle Staged in the Plugins Folder Under Its Plugin Identifier, and Wait Until It Is Ready.
    ///
    /// A nonempty `name` must be that identifier.
    ///
    /// The running bundle stops first and returns when the new one fails. The caller holds [`Context::plugin_folder`].
    async fn install_bundle(&self, staged: std::path::PathBuf, name: &str, enabled: bool) -> Result<PluginEntry>;
    fn plugin_admission_failures(&self) -> Result<Vec<(String, String)>>;
    async fn refresh_plugin_states(&self) -> Result<()>;
    fn suites(&self) -> Result<Vec<(String, Suite)>>;
    async fn materialize(&self, plugin: &str, template: &str, parameters: HashMap<String, Value>) -> Result<Origin>;
    fn progress(&self, execution: &str) -> Result<watch::Receiver<Progress>>;
    fn pending(&self) -> Result<Vec<(String, PromptsCreateRequest)>>;
    fn answer(&self, execution: &str, answer: PromptsCreateResponse) -> Result<()>;
    async fn record_answer(&self, execution: &str, request_id: &str, fingerprint: &[u8], answer: PromptsCreateResponse) -> Result<Receipt>;
}

/* === Implementations === */

impl Context {
    pub fn resolve_execution<'a>(&'a self, selected: Option<&'a str>, action: &str) -> Result<&'a str> {
        let trusted = self.caller.as_ref().map(|caller| caller.execution.as_str());
        crate::resources::resolve_execution(trusted, selected, action)
    }

    pub async fn storage<O: NativeOperation<Endpoints = ()>>(&self, request: O::Request) -> Result<O::Response> {
        if let Some(caller) = &self.caller {
            let operations =
                self.operations.with_scope(caller.execution.clone()).map_err(|source| Error::Permission(format!("{}: {source}", O::ID)))?;
            return operations.call_native::<O>(request).await.map_err(|source| Error::Native { action: O::ID, source });
        }
        self.operations.call_native::<O>(request).await.map_err(|source| Error::Native { action: O::ID, source })
    }
}

/* === Public Functions === */

pub async fn complete<T>(action: &str, timeout: Duration, work: impl Future<Output = Result<T>>) -> Result<T> {
    match tokio::time::timeout(timeout, work).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(Error::Invalid(message))) => Err(Error::Invalid(format!("{action}: {message}"))),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(Error::Deadline(action.into())),
    }
}
/// Wait on Host Storage From Synchronous Code, Such as an Archive Writer or Reader, Off a Multi-Threaded Worker.
///
/// A single-threaded runtime cannot run the storage call while its only thread waits for it, so it is refused there.
pub(crate) fn block<T>(future: impl Future<Output = T>) -> Result<T> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            Ok(tokio::task::block_in_place(|| handle.block_on(future)))
        }
        _ => Err(Error::Invalid("Stream Native File: Run on a Multi-Threaded Runtime".into())),
    }
}
/// Admit Background Work the Host Settles on Shutdown, Dropping It Once Shutdown Begins So the Host Stops Promptly.
pub(crate) fn stoppable_work<T: Send + 'static>(
    context: &Context, action: &'static str, work: impl Future<Output = Result<T>> + Send + 'static,
) -> Result<oneshot::Receiver<Result<T>>> {
    let (sender, receiver) = oneshot::channel();
    let host = context.host.clone();
    let mut changes = host.changes();
    context.host.spawn_work(Box::pin(async move {
        tokio::pin!(work);
        let result = loop {
            if host.shutting_down() {
                break Err(Error::Cancelled(format!("{action}: The Host Stopped; the Next Request Creates It")));
            }
            tokio::select! {
                result = &mut work => break result,
                changed = changes.changed() => if changed.is_err() {
                    break Err(Error::Cancelled(format!("{action}: The Host Stopped; the Next Request Creates It")));
                },
            }
        };
        let _ = sender.send(result);
    }))?;
    Ok(receiver)
}
pub(crate) fn page_size(requested: u32, configured: usize) -> Result<usize> {
    let maximum = MAX_PAGE_ITEMS.min(configured);
    if requested as usize > maximum {
        return Err(Error::Invalid(format!("List: Request at Most {maximum} Items and Follow the Returned Cursor")));
    }
    Ok(if requested == 0 { DEFAULT_PAGE_ITEMS.min(maximum) } else { requested as usize })
}
pub fn status(error: Error) -> Status {
    if let Error::Caller(failure) = &error {
        let wire = model::Failure::from(failure);
        let mut status = Status::with_details(Code::PermissionDenied, failure.to_string(), wire.encode_to_vec().into());
        status.set_source(Arc::new(error));
        return status;
    }
    let code = match &error {
        Error::Unimplemented(_) => Code::Unimplemented,
        Error::Permission(_) => Code::PermissionDenied,
        Error::Deadline(_) => Code::DeadlineExceeded,
        Error::NotFound(_) => Code::NotFound,
        Error::Precondition(_) | Error::Stale(_) => Code::FailedPrecondition,
        Error::Bound(_) => Code::ResourceExhausted,
        Error::Conflict(_) => Code::Aborted,
        Error::Unavailable(_) => Code::Unavailable,
        Error::Native { source, .. } if crate::native::transient(source) => Code::Unavailable,
        Error::Native { .. } => Code::Internal,
        Error::Cancelled(_) => Code::Cancelled,
        Error::Storage(error) => storage_code(error),
        Error::Decode(_) | Error::Invalid(_) | Error::Caller(_) => Code::InvalidArgument,
    };
    let mut status = Status::new(code, error.to_string());
    status.set_source(Arc::new(error));
    status
}
/// The Code a Watch's Failure Carries When the Host Ends It at Its Deadline and Asks the Client to Reopen It.
pub const REOPEN: &str = "watch_reopen";

/// End a Watch at Its Deadline: the Routine End of a Long Stream, Which the Client Reopens Without Reporting a Failure.
pub(crate) fn reopen(action: &str) -> Status {
    let failure = model::Failure {
        classification: model::Classification::TimedOut as i32,
        code: REOPEN.into(),
        message: format!("{action}: Reopen After Its Deadline"),
        ..Default::default()
    };
    Status::with_details(Code::DeadlineExceeded, failure.message.clone(), failure.encode_to_vec().into())
}
pub fn bounded_reply<T: prost::Message>(context: &Context, reply: T) -> Result<T> {
    if reply.encoded_len() > context.settings.message_bytes {
        return Err(Error::Bound("Receive Reply: Reduce the Selection or Page Limit to Fit the Configured Message Bound".into()));
    }
    Ok(reply)
}

/* === Private Functions === */

/// A Request the Caller Can Correct Keeps a Caller Code; a Store That Fails Under a Valid Request Is the Host's Fault, Logged as an Error.
fn storage_code(error: &dokime_storage::Error) -> Code {
    use dokime_storage::Error;
    match error {
        Error::NotFound(_) => Code::NotFound,
        Error::Permission(_) => Code::PermissionDenied,
        Error::Conflict(_) => Code::Aborted,
        Error::AlreadyExists(_) => Code::AlreadyExists,
        Error::Invalid(_) => Code::InvalidArgument,
        Error::Budget { .. } => Code::ResourceExhausted,
        Error::Data(_) | Error::Incompatible(_) | Error::Settings { .. } => Code::FailedPrecondition,
        Error::Corrupt(_) => Code::DataLoss,
        error if error.transient() => Code::Unavailable,
        Error::Worker(_)
        | Error::Database(_)
        | Error::Io(_)
        | Error::Decode(_)
        | Error::Arrow(_)
        | Error::Query(_)
        | Error::Engine(_)
        | Error::Json(_)
        | Error::Preview(_)
        | Error::Zip(_) => Code::Internal,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(kind: harmos_runtime::BackendFailure) -> Error {
        Error::Native {
            action: "Open Follow",
            source: harmos_runtime::Error::Backend {
                operation: "source",
                kind,
                source: "Connect FTP Server: no answer within 10s".into(),
            },
        }
    }

    #[test]
    fn a_transient_backend_failure_is_unavailable_not_internal() {
        assert_eq!(status(backend(harmos_runtime::BackendFailure::Transient)).code(), Code::Unavailable);
        assert_eq!(status(backend(harmos_runtime::BackendFailure::Permanent)).code(), Code::Internal);
        let unavailable =
            harmos_runtime::operations::ServingError::Native(Arc::new(status(backend(harmos_runtime::BackendFailure::Transient))));
        assert_eq!(crate::native::classify(&unavailable), harmos_runtime::operations::FailureKind::Transient);
    }

    #[test]
    fn a_watch_deadline_asks_for_a_reopen_by_code() {
        let status = reopen("Watch Cases");
        assert_eq!(status.code(), Code::DeadlineExceeded);
        assert_eq!(model::Failure::decode(status.details()).unwrap().code, REOPEN);
    }

    #[test]
    fn a_failing_store_is_a_host_fault() {
        let io = Error::Storage(dokime_storage::Error::Io(std::io::Error::other("disk full")));
        assert_eq!(status(io).code(), Code::Internal);
        assert_eq!(status(Error::Storage(dokime_storage::Error::NotFound("Execution".into()))).code(), Code::NotFound);
    }

    #[tokio::test]
    async fn admissions_hold_one_key_and_let_others_through() {
        let admissions = Admissions::default();
        let first = admissions.admit("a").await;
        let _other = admissions.admit("b").await;
        assert!(tokio::time::timeout(std::time::Duration::from_millis(20), admissions.admit("a")).await.is_err());
        drop(first);
        let _again = admissions.admit("a").await;
    }
}
