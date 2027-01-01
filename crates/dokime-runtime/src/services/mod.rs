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

mod access_credentials;
#[cfg(test)]
mod atomic_imports;
mod clock;
pub(crate) mod composition;
#[cfg(test)]
mod file_captures;
#[cfg(test)]
pub(crate) mod growing_artifacts;
mod local_access;
#[cfg(test)]
mod plot_views;
#[cfg(test)]
mod record_fanout;
pub(crate) mod root_claim;
#[cfg(test)]
mod sample_follow;
mod state;
mod status;
#[cfg(test)]
mod step_samples;
#[cfg(test)]
mod stop_waits;
#[cfg(test)]
mod upload_owners;

/* === Re-Exports === */

pub use root_claim::{credential_namespace, detach_credentials};

pub use clock::WallClock;
pub use dokime_operations::host::ClientSettings;
pub use local_access::LocalCredential;

/* === Imports === */

// Standard Library Imports
use std::fs;
use std::fs::OpenOptions;
use std::fs::TryLockError;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, Weak};
use std::time::Duration;
use std::{collections::BTreeSet, net::SocketAddr, path::Path, sync::Arc};

// Third Party Imports
use harmos_operations::plugins::Watch;
use harmos_protocol::host::PluginState;
use harmos_protocol::host::plugin_change::Kind;
use harmos_protocol::host::{PluginsWatchRequest, plugins_watch_response::Event};
use harmos_runtime::grpc::Attached;
use harmos_runtime::grpc::middleware::{Enter, Invocation, Middleware, Observation};
use harmos_runtime::operations::OperationManager;
use harmos_runtime::operations::StreamSettings;
use harmos_runtime::services::status::Registration;
use harmos_runtime::services::status::Status;
use harmos_runtime::storage::sources::Trust;
use harmos_runtime::{Refusal, Runtime};
use prost_types::Timestamp;
use tokio::sync::Mutex;
use tokio::sync::watch::{self, Sender};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

// Local Imports
use crate::host::RootLease;
use crate::{Error, Host, HostSettings, Result};
use composition::Application;
use dokime_operations::host;
use dokime_operations::host::Context;
use dokime_operations::host::HostIdentity;
use dokime_operations::host::content;
use dokime_operations::host::credentials::{CredentialNamespace, Vault};
use dokime_operations::host::evidence::traceability::defaults::Defaults;
use dokime_operations::host::executions::commands;
use dokime_operations::host::files::captures::Captures;
use dokime_operations::host::files::follows::Follows;
use dokime_operations::host::files::sources::PluginSecrets;
use dokime_operations::native::Binding;
use dokime_protocol::host::HostBuild;
use dokime_storage::BackendLease;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(crate) struct ClientWatches {
    active: Sender<BTreeSet<u64>>,
    next: AtomicU64,
}

/// The Transport Call Identity of One Open Client Watch.
struct WatchCall(u64);

impl Default for ClientWatches {
    fn default() -> Self {
        Self {
            active: watch::channel(BTreeSet::new()).0,
            next: AtomicU64::new(0),
        }
    }
}
impl ClientWatches {
    pub async fn settle(&self) -> Result<()> {
        let mut active = self.active.subscribe();
        while !active.borrow_and_update().is_empty() {
            active.changed().await.map_err(|source| Error::Invalid(format!("Settle Client Watches: {source}")))?;
        }
        Ok(())
    }
}
// A Watch Settles When Its Transport Sends the Final Status, Not When Its Handler Returns, So
// Detaching the Listener Never Cuts a Finished Watch's Last Frames.
impl Middleware for ClientWatches {
    fn enter<'a>(&'a self, call: &'a mut Invocation) -> Enter<'a> {
        Box::pin(async move {
            let path = call.path();
            if path.starts_with("/dokime.host.v1.") && path.ends_with("/Watch") {
                let watch = self.next.fetch_add(1, Ordering::Relaxed);
                call.context_mut().insert(WatchCall(watch))?;
                self.active.send_modify(|active| {
                    active.insert(watch);
                });
            }
            Ok(())
        })
    }
    fn observe(&self, call: &Invocation, _: Observation) {
        if let Some(watch) = call.context().get::<WatchCall>() {
            self.active.send_modify(|active| {
                active.remove(&watch.0);
            });
        }
    }
}

pub struct Server {
    endpoint: SocketAddr,
    credential: Option<LocalCredential>,
    host: Host,
    listener: Option<Attached>,
    status: Arc<Status>,
    status_task: Option<JoinHandle<Result<()>>>,
    plugin_task: Option<JoinHandle<Result<()>>>,
    plugin_observation: CancellationToken,
    _status_registration: Arc<Registration>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Drop for Assembly {
    fn drop(&mut self) {
        if let Err(error) = crate::host::release_root(&self.root_lease) {
            tracing::error!(%error, "Release the Root With Its Last Host");
        }
    }
}

impl Server {
    pub fn endpoint(&self) -> SocketAddr {
        self.endpoint
    }

    /// The Bearer a Private Server Admits; None When Any Local Client May Call It.
    pub fn credential(&self) -> Option<&LocalCredential> {
        self.credential.as_ref()
    }
    pub fn status(&self) -> &Arc<Status> {
        &self.status
    }
    pub fn host(&self) -> &Host {
        &self.host
    }
    pub async fn close(mut self) -> Result<()> {
        self.plugin_observation.cancel();
        if let Some(task) = self.plugin_task.take() {
            task.await??;
        }
        self.host.executions.shutdown().await?;
        // Every Product Watch Ends on Shutdown; a Client That Stops Reading Is Cut When the Listener Detaches.
        let assembly = self.host.assembly.as_ref().expect("assembled host");
        match tokio::time::timeout(assembly.close_timeout, assembly.client_watches.settle()).await {
            Ok(settled) => settled?,
            Err(_) => tracing::warn!(
                timeout = ?assembly.close_timeout,
                "Settle Client Watches: A Client Stopped Reading; Detaching the Listener Ends Its Watch"
            ),
        }
        if let Some(listener) = self.listener.take() {
            listener.detach().await?;
        }
        self.host.shutdown().await?;
        if let Some(task) = self.status_task.take() {
            task.await??;
        }
        Ok(())
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.plugin_observation.cancel();
        if let Some(task) = self.plugin_task.take() {
            task.abort();
        }
        if let Some(task) = self.status_task.take() {
            task.abort();
        }
    }
}

/* === Public Functions === */

/// Remove Protected Values Before Explicitly Discarding a Storage Root.
/// The Host Must Be Stopped; Evidence and the Root Itself Are Retained. Only Entries Inside `namespace`, the
/// Namespace the Root's Host Ran With, Are Removed.
pub fn remove_credentials(root: &Path, namespace: &CredentialNamespace) -> Result<()> {
    if !root.join(crate::layout::IDENTITY).is_file() {
        return Ok(());
    }
    let namespace = &credential_namespace(root, namespace)?;
    let lease = OpenOptions::new().create(true).truncate(false).read(true).write(true).open(root.join("local.lock"))?;
    match lease.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(Error::OccupiedRoot(root.to_owned())),
        Err(TryLockError::Error(error)) => return Err(error.into()),
    }
    let host_id = fs::read_to_string(root.join(crate::layout::IDENTITY))?;
    let settings = dokime_storage::settings::Settings::open(root)?;
    // A Copied Folder Carries the Identity and Catalogs, Never the Native Owner Claim.
    root_claim::require_owner(root, &host_id, &settings, namespace)?;
    crate::host::earlier::adopt_credential_slots(&settings, namespace, &host_id)?;
    let vault = Vault::new(namespace, &host_id);
    host::remove_root_secrets(&settings, &vault)?;
    access_credentials::Store::new(settings, vault, true).remove()?;
    root_claim::release(root, &host_id, namespace)?;
    // Unlock Before Closing, So the Root Is Free When This Call Returns.
    lease.unlock()?;
    Ok(())
}

/// Serve on an Open Loopback Endpoint That Any Local Client May Call, Such as `dokime server`.
pub async fn serve(endpoint: SocketAddr, root: &Path, host_settings: HostSettings, settings: ClientSettings) -> Result<Server> {
    // Erased So Callers' Futures Stay Shallow Enough for the Compiler to Prove Them Send.
    let opening: std::pin::Pin<Box<dyn Future<Output = Result<Server>> + Send + '_>> =
        Box::pin(open(endpoint, root, host_settings, settings, None));
    opening.await
}

/// Serve on a Random Loopback Port That Admits Only Callers Holding [`Server::credential`].
pub async fn serve_private(root: &Path, host_settings: HostSettings, settings: ClientSettings) -> Result<Server> {
    let credential = LocalCredential::random()?;
    let opening: std::pin::Pin<Box<dyn Future<Output = Result<Server>> + Send + '_>> =
        Box::pin(open(([127, 0, 0, 1], 0).into(), root, host_settings, settings, Some(credential)));
    opening.await
}

async fn open(
    endpoint: SocketAddr, root: &Path, host_settings: HostSettings, settings: ClientSettings, credential: Option<LocalCredential>,
) -> Result<Server> {
    if !endpoint.ip().is_loopback() {
        return Err(Error::Invalid("Use the Authenticated Remote Listener for Non-Loopback Access".into()));
    }
    if settings.read_timeout.is_zero()
        || settings.mutation_timeout.is_zero()
        || settings.watch_timeout.is_zero()
        || settings.max_cases == 0
        || settings.page_items == 0
        || settings.stream_buffer == 0
        || settings.message_bytes < 1024
    {
        return Err(Error::Invalid("Serve with Positive Deadlines and Bounds, and at Least 1024 Message Bytes".into()));
    }
    let host = Host::open(root, host_settings, settings.clone()).await?;
    let assembly = host.assembly.as_ref().expect("assembled host");
    let runtime = assembly.runtime.clone();
    let context = assembly.context.clone();
    let status = assembly.status.clone();
    let registration = assembly.registration.clone();
    let backend_id = host.store.identity().to_owned();
    let mut changes = context.host.changes();
    let weak_host = Arc::downgrade(&context.host);
    let plugin_context = Arc::downgrade(&context);
    runtime.grpc().register_middleware(assembly.client_watches.clone())?;
    let policy = &host.policy;
    if let Some(gate) = policy.gate() {
        runtime.grpc().register_middleware(gate)?;
    }
    runtime
        .grpc()
        .configure_access(
            composition::access_settings(&settings),
            Arc::new(access_credentials::Store::new(
                host.store.host_settings().clone(),
                Vault::new(&host.settings.credentials, &backend_id),
                policy.allows_remote_access(),
            )),
        )
        .await?;
    let mut transport = composition::transport(&settings);
    transport.address = endpoint;
    let listener = match &credential {
        Some(credential) => runtime.grpc().attach_admitted(transport, credential.admission()).await?,
        None => runtime.grpc().attach(transport).await?,
    };
    let endpoint = listener.local_addr();
    let plugin_observation = CancellationToken::new();
    let plugin_task = tokio::spawn(observe_plugins(
        runtime.operations.clone(),
        plugin_context,
        settings.clone(),
        plugin_observation.clone(),
        status.clone(),
    ));
    let changed_registration = registration.clone();
    let status_task = tokio::spawn(async move {
        while changes.changed().await.is_ok() {
            changed_registration.changed().map_err(|source| status::failure("Refresh Host Status", source))?;
            if weak_host.upgrade().is_none_or(|host| host.shutting_down()) {
                break;
            }
        }
        Ok(())
    });
    Ok(Server {
        endpoint,
        credential,
        host,
        listener: Some(listener),
        status,
        status_task: Some(status_task),
        plugin_task: Some(plugin_task),
        plugin_observation,
        _status_registration: registration,
    })
}

/* === Private Functions === */

/// One Key of the User's Global Git Configuration, Absent When Git or the Key Is Missing.
fn git_config(key: &str) -> Option<String> {
    let output = crate::process::command("git").args(["config", "--global", "--get", key]).output().ok()?;
    let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !value.is_empty()).then_some(value)
}

pub(crate) struct Assembly {
    pub runtime: Arc<Runtime<Application>>,
    pub context: Arc<Context>,
    pub status: Arc<Status>,
    pub registration: Arc<Registration>,
    pub close_timeout: Duration,
    pub backend_lease: BackendLease,
    pub client_watches: Arc<ClientWatches>,
    /// Released With the Last Assembled Host, So Background Work Holding a Bare Host Handle Never Keeps the Root.
    pub root_lease: RootLease,
}

pub(crate) async fn assemble(host: &Host, root: &Path, settings: &ClientSettings) -> Result<Assembly> {
    crate::host::earlier::adopt_credential_slots(host.store.host_settings(), &host.settings.credentials, host.store.identity())?;
    let backend_id = host.store.identity().to_owned();
    let identity = HostIdentity {
        backend_id: backend_id.clone(),
        epoch: uuid::Uuid::now_v7().to_string(),
        build: HostBuild {
            source_revision: env!("DOKIME_SOURCE_REVISION").into(),
            channel: env!("DOKIME_BUILD_CHANNEL").into(),
        },
        target: dokime_packaging::bundle::native_target().into(),
        started_at: Some(Timestamp {
            seconds: host.now_ns().div_euclid(1_000_000_000),
            nanos: host.now_ns().rem_euclid(1_000_000_000) as i32,
        }),
        display_name: sysinfo::System::host_name().ok().filter(|name| !name.trim().is_empty()).unwrap_or_else(|| "This Computer".into()),
    };
    let binding = Arc::new(Binding::default());
    let client_watches = Arc::new(ClientWatches::default());
    let (runtime, backend_lease, plugins) = Box::pin(composition::launch(host, root, settings, binding.clone())).await?;
    let status = runtime.services().configure_status(status::settings(settings, backend_id.clone()))?;
    // Sources Resolve Secrets Through the Host Context, Reached Once It Is Bound.
    let sources = Arc::new(runtime.sources(Arc::new(PluginSecrets(binding.clone())), Trust::default())?);
    let administration = Arc::new(Mutex::new(()));
    let catalogs = Arc::new(RwLock::new(Vec::new()));
    let state = state::State {
        status: status.clone(),
        root: root.to_owned(),
        host: host.clone(),
        operations: runtime.operations.clone(),
        catalogs: catalogs.clone(),
        identity,
        appearance: host.installed_appearance(settings.message_bytes),
    };
    let context = Arc::new(Context {
        administration,
        plugin_folder: Arc::default(),
        reports: Arc::default(),
        archives: Arc::default(),
        inputs: Arc::default(),
        imports: Arc::default(),
        uploads: Arc::default(),
        sync: Arc::default(),
        host: Arc::new(state),
        settings: settings.clone(),
        operations: runtime.operations.clone(),
        caller: None,
        captures: Arc::new(Captures::new(host.settings.capture.clone(), sources.clone())),
        follows: Arc::new(Follows::new(host.settings.capture.clone(), sources)),
        views: Arc::default(),
        artifacts: Arc::default(),
        traceability: Arc::new(Defaults::new(git_config)),
    });
    host.executions.bind_context(&context)?;
    host.executions
        .inner
        .runtime
        .set(Arc::downgrade(&runtime))
        .map_err(|_| Error::Invalid("Bind Execution Runtime: Assemble Once".into()))?;
    host.executions.inner.library_plugins.set(plugins).map_err(|_| Error::Invalid("Bind Execution Plugins: Assemble Once".into()))?;
    host.executions.recover().await?;
    let now = host.now_ns();
    commands::recover(
        &context,
        Timestamp {
            seconds: now.div_euclid(1_000_000_000),
            nanos: now.rem_euclid(1_000_000_000) as i32,
        },
    )
    .await?;
    binding.bind(&context)?;
    runtime
        .services()
        .register::<host::sync::Service>(host::sync::ID, harmos_runtime::services::POLICY)
        .await
        .map_err(|source| Error::Invalid(format!("Start Sync: {source}")))?;
    content::validate_root(&context).await?;
    context.host.refresh_plugin_states().await?;
    host::register_redactions(&context)?;
    let registration = Arc::new(
        status
            .contribute(Arc::new(status::Facts {
                host: Arc::downgrade(&context.host),
                plugins: catalogs,
            }))
            .map_err(|source| status::failure("Contribute Host Status", source))?,
    );
    Ok(Assembly {
        runtime,
        context,
        status,
        registration,
        close_timeout: settings.mutation_timeout,
        backend_lease,
        client_watches,
        root_lease: host.root_lease.clone(),
    })
}

async fn observe_plugins(
    operations: OperationManager, context: Weak<Context>, settings: ClientSettings, cancellation: CancellationToken, status: Arc<Status>,
) -> Result<()> {
    loop {
        let mut watch = operations.download_protobuf::<Watch>(
            PluginsWatchRequest { name: None, at: None },
            StreamSettings {
                items: NonZeroUsize::new(settings.stream_buffer).unwrap(),
                bytes: NonZeroUsize::new(settings.message_bytes).unwrap(),
            },
        )?;
        loop {
            let event = tokio::select! {
                biased;
                _ = cancellation.cancelled() => {
                    watch.request_cancel();
                    match watch.join().await {
                        Ok(_) | Err(harmos_runtime::Error::OperationRefused(Refusal::Cancelled { .. })) => {}
                        Err(source) => return Err(source.into()),
                    }
                    return Ok(());
                }
                event = watch.next() => event?,
            };
            let Some(event) = event else {
                return Err(Error::Invalid("Observe Plugins: Reopen the Closed Plugin Watch".into()));
            };
            let Some(context) = context.upgrade() else {
                watch.request_cancel();
                match watch.join().await {
                    Ok(_) | Err(harmos_runtime::Error::OperationRefused(Refusal::Cancelled { .. })) => {}
                    Err(source) => return Err(source.into()),
                }
                return Ok(());
            };
            if let Some(Event::Change(change)) = &event.event {
                // A Plugin That Stops Loses Its Follows; a Reconnecting One Keeps Them.
                let stopping = [PluginState::Stopping as i32, PluginState::Stopped as i32];
                match &change.kind {
                    Some(Kind::Entry(entry)) if stopping.contains(&entry.state) => context.follows.forget(&entry.name),
                    Some(Kind::Deleted(name)) => context.follows.forget(name),
                    _ => {}
                }
                let fields = match &change.kind {
                    Some(Kind::Entry(entry)) => [("plugin".into(), entry.name.clone()), ("state".into(), entry.state.to_string())].into(),
                    Some(Kind::Deleted(name)) => [("plugin".into(), name.clone()), ("deleted".into(), true.to_string())].into(),
                    None => return Err(Error::Invalid("Observe Plugins: Supply Its Change".into())),
                };
                let observation = harmos_protocol::host::status::Event {
                    target: "dokime.plugins".into(),
                    level: "INFO".into(),
                    fields,
                    ..Default::default()
                };
                status.record_log(observation.clone()).map_err(|source| status::failure("Record Plugin Log", source))?;
                status.record_trace(observation).map_err(|source| status::failure("Record Plugin Trace", source))?;
            }
            context.host.refresh_plugin_states().await?;
            // Registered Declarations Seed Their Missing Secret Defaults; a Locked Credential Store Keeps Plugins Observed.
            let registered = match &event.event {
                Some(Event::Snapshot(snapshot)) => snapshot.entries.as_slice(),
                Some(Event::Change(change)) => match &change.kind {
                    Some(Kind::Entry(entry)) => std::slice::from_ref(entry),
                    _ => &[],
                },
                _ => &[],
            };
            if let Err(error) = host::plugins::secrets::seed_defaults(&context, registered).await {
                tracing::warn!(%error, "Seed Plugin Secret Defaults: Kept Secret Storage Unchanged");
            }
            context.host.signal_change();
            // A Store Appearing or Going Away Changes What Sync Can Select.
            context.sync.wake();
            if matches!(event.event, Some(Event::ResyncRequired(_))) {
                watch.request_cancel();
                match watch.join().await {
                    Ok(_) | Err(harmos_runtime::Error::OperationRefused(Refusal::Cancelled { .. })) => {}
                    Err(source) => return Err(source.into()),
                }
                break;
            }
        }
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::{env, env::consts::EXE_SUFFIX, error::Error, num::NonZeroUsize, sync::Arc, time::Duration};

    use harmos_protocol::host::PluginState;
    use harmos_protocol::model::{Declarations, StorageTransferSettings, StreamDeclaration};
    use harmos_protocol::policy::UNBOUNDED;
    use harmos_runtime::streams::Item;
    use prost::Message;
    use prost_types::Timestamp;
    use tokio_stream::StreamExt;
    use tonic::transport::Endpoint;

    use super::{ClientSettings, WallClock, serve};
    use crate::{CaptureSettings, ControlledClock, Host, HostSettings, PlacementSettings, PluginProcess};
    use dokime_client_internal::Client;
    use dokime_operations::host::executions::commands;
    use dokime_operations::host::plots::snapshots;
    use dokime_operations::host::reports;
    use dokime_operations::host::storage::administration;
    use dokime_protocol::host::executions::{ExecutionCommandAction, ExecutionCommandPhase, ExecutionCommandReceipt};
    use dokime_protocol::host::plots::{PlotRequest, SnapshotsWatchRequest};
    use dokime_protocol::host::{ExecutionOutcome, ReportSubject, ReportsCreateRequest, report_subject};
    use dokime_protocol::model::{EvidenceScope, Import, Origin, PluginRun, Termination, origin};
    use dokime_storage::persisted::Scope;
    use dokime_storage::storage_defaults;
    use dokime_storage::{Execution, Sample};
    use dokime_test_support::credentials;

    #[derive(dokime::Message)]
    #[dokime(package = "fixture.live")]
    struct Reading {
        value: u64,
    }

    fn test_settings() -> (HostSettings, ClientSettings) {
        let settings = HostSettings {
            installation: None,
            placement: PlacementSettings {
                reconnect_delay: Duration::from_secs(1),
                stream_window: NonZeroUsize::new(8).unwrap(),
                interval_window: crate::INTERVAL_WINDOW,
                interval_lag: crate::INTERVAL_LAG,
                message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
                plugin_load: crate::PLUGIN_LOAD,
            },
            storage: storage_defaults(),
            clock: Arc::new(ControlledClock::new(1_000_000_000)),
            capture: CaptureSettings::default(),
            credentials: credentials::namespace(),
        };
        let operations = ClientSettings {
            read_timeout: crate::PLUGINS_TIMEOUT,
            mutation_timeout: crate::PLUGINS_TIMEOUT,
            watch_timeout: UNBOUNDED,
            max_cases: 1000,
            page_items: 50,
            message_bytes: settings.placement.message_bytes.get(),
            stream_buffer: settings.placement.stream_window.get(),
        };
        (settings, operations)
    }

    fn test_execution() -> Execution {
        Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::PluginRun(PluginRun {
                    plugin: "fixture".into(),
                    template: "fixture.test.run".into(),
                    digest: vec![1],
                    started_at: Some(Timestamp::default()),
                    test_case: Some(Default::default()),
                })),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn report_at_records_preserves_filtered_histograms() -> Result<(), Box<dyn Error>> {
        use dokime::prelude::{Plugin, Producer, Record, Stream, Suite, Template};
        use dokime_operations::host::{documents, files};
        use dokime_protocol::documents::{Document, Histogram, Section, Trace};
        use dokime_protocol::host::{
            FilesReadRequest,
            evidence::RecordsAppendRequest,
            plots::{PlotEnvelope, PlotHistogramSeries, PlotStatistics, SnapshotsListRequest, plot_analysis_result},
        };
        use dokime_protocol::model::{Suites, card};

        #[derive(dokime::Stream)]
        #[dokime(package = "fixture.live", label = "Distance")]
        struct Distance {
            #[dokime(label = "Distance", unit = "m")]
            meters: f64,
        }

        #[derive(dokime::Record)]
        #[dokime(package = "fixture.events", label = "Status")]
        struct Status {
            #[dokime(label = "Event")]
            event: String,
        }

        fn histogram(envelope: &PlotEnvelope) -> (PlotHistogramSeries, PlotStatistics) {
            let payload = envelope.payload.as_ref().unwrap();
            let Some(plot_analysis_result::Kind::Histogram(result)) =
                payload.analysis.as_ref().and_then(|a| a.result.as_ref()?.kind.as_ref())
            else {
                panic!("Expected Histogram")
            };
            let series = &result.series[0];
            assert_eq!(series.bins.iter().map(|bin| bin.count).sum::<u64>(), series.count);
            (series.clone(), payload.statistics.clone().unwrap())
        }

        credentials::run(Box::pin(async {
            let root = credentials::tempdir()?;
            let (mut settings, operations) = test_settings();
            settings.storage.flush_rows = NonZeroUsize::new(2).unwrap();
            let host = Host::open(root.path(), settings, operations).await?;
            let context = &host.assembly.as_ref().unwrap().context;
            let plots = ["connected", "disconnected"].map(|event| Histogram {
                identifier: event.into(),
                y: vec![Trace::from(Distance::meters().at(Status::record(), None))],
                filters: vec![Status::event().eq(event)],
                ..Default::default()
            });
            let document = Document {
                sections: vec![Section {
                    cards: plots.map(Into::into).into(),
                    ..Section::new("Connections")
                }],
                ..Document::new("Report")
            };
            let template = Template {
                identifier: "run".into(),
                label: "Run".into(),
                records: vec![Status::record().into()],
                execution_document: Some(document.into()),
                ..Template::of::<()>()
            };
            let suite = Suite {
                identifier: "fixture.test".into(),
                label: "Test".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            };
            let catalog = Plugin {
                identifier: "fixture".into(),
                suites: vec![suite],
                streams: vec![Producer::new(Distance::stream(), async |_, _| Ok(()))],
                ..Plugin::of::<()>("1.0.0")
            }
            .declarations()?;
            // Read the Plots Back as the Host Shows Them: Stored Stream and Record Names, Declared Labels.
            let suites = catalog.sections.iter().find(|section| section.r#type == "dokime.model.v1.Suites").unwrap();
            let suites = Suites::decode(suites.payload.as_slice())?.suites;
            let document = suites[0].templates[0].execution_document.as_ref().unwrap();
            let frozen = host.store.frozen_catalog(&catalog.encode_to_vec())?;
            let plots = document.sections[0].cards.iter().map(|card| {
                let Some(card::Body::Plot(plot)) = &card.body else { panic!("Expected a Plot") };
                let mut plot = plot.clone();
                frozen.describe(None, &mut plot);
                plot
            });
            host.store.create(&Execution {
                catalog: catalog.encode_to_vec(),
                ..test_execution()
            })?;
            let id = "execution";
            host.store.open_stream(id, "fixture.distance")?;

            // The first record has no preceding sample. The last lands one nanosecond before the stop.
            for (source_ns, meters, event) in [
                (0, None, "connected"),
                (2, Some(10.), "connected"),
                (900_000_000, Some(20.), "disconnected"),
                (999_999_999, Some(30.), "connected"),
            ] {
                if let Some(meters) = meters {
                    let sample = Sample {
                        stream: "fixture.distance".into(),
                        source_ns: source_ns - 1,
                        row: Distance { meters }.encode_to_vec(),
                        ..Default::default()
                    };
                    host.store.append_samples(id, &[sample]).await?;
                }
                let record = RecordsAppendRequest {
                    kind: "fixture.status".into(),
                    payload: Status { event: event.into() }.encode_to_vec(),
                    ..Default::default()
                };
                let evidence = dokime_storage::Evidence {
                    kind: format!("record:{}", record.kind),
                    source_ns,
                    payload: record.encode_to_vec(),
                    ..Default::default()
                };
                host.store.append(id, evidence).await?;
            }

            let scope = EvidenceScope {
                execution_id: Some(id.into()),
                ..Default::default()
            };
            let requests = plots.map(|plot| documents::plot::request(&plot, scope.clone())).collect::<Result<_, _>>()?;
            let live = snapshots::list::handle(context, SnapshotsListRequest { requests, ..Default::default() }).await?;
            let expected = live.envelopes.iter().map(histogram).collect::<Vec<_>>();
            let [(connected, _), (disconnected, _)] = expected.as_slice() else { panic!("Expected Two Histograms") };
            let span = |s: &PlotHistogramSeries| (s.bins[0].lower, s.bins.last().unwrap().upper);
            assert_eq!((connected.count, span(connected)), (2, (10., 30.)));
            assert_eq!(disconnected.count, 1);
            assert!((span(disconnected).0..=span(disconnected).1).contains(&20.));

            host.store.close_streams(id)?;
            host.store.close(id, Termination::Stopped, ExecutionOutcome::default()).await?;
            host.store.seal(id, Timestamp { seconds: 1, nanos: 0 })?;
            let file = reports::create::freeze(context, id).await?.file.unwrap();
            let mut html = Vec::new();
            while (html.len() as u64) < file.length {
                let read = FilesReadRequest {
                    file: Some(file.clone()),
                    offset: html.len() as u64,
                    ..Default::default()
                };
                let reply = files::read::handle(context, read).await?;
                assert!(!reply.data.is_empty());
                html.extend(reply.data);
            }
            let capture = reports::embedded(&html)?;
            assert_eq!(capture.records.iter().map(|page| page.records.len()).sum::<usize>(), 4);
            let frozen = &capture.executions[0].plots.as_ref().unwrap().envelopes;
            assert_eq!(frozen.iter().map(histogram).collect::<Vec<_>>(), expected);
            host.shutdown().await?;
            Ok(())
        }))
    }

    #[test]
    fn live_plot_admission() -> Result<(), Box<dyn Error>> {
        credentials::run(Box::pin(async {
            // Start a Host With a Controlled Execution Clock and No Sampling Plugin.
            let root = credentials::tempdir()?;
            let (settings, operations) = test_settings();
            let host = Host::open(root.path(), settings, operations).await?;
            host.store.create(&Execution {
                identifier: "execution".into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                catalog: Declarations {
                    types: Some(<Reading as dokime::encoding::contract::Message>::types()),
                    streams: vec![StreamDeclaration {
                        id: "readings".into(),
                        row: <Reading as dokime::encoding::contract::Message>::name(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }
                .encode_to_vec(),
                ..Default::default()
            })?;
            host.store.open_stream("execution", "readings")?;
            let context = &host.assembly.as_ref().unwrap().context;
            let request = PlotRequest {
                plot_id: Some("readings".into()),
                stream: "readings".into(),
                y_keys: vec!["value".into()],
                scope: Some(EvidenceScope {
                    cycle_id: Some("cycle".into()),
                    execution_id: Some("execution".into()),
                    ..Default::default()
                }),
                window_s: Some(60.0),
                ..Default::default()
            };
            let mut updates = snapshots::watch::handle(
                context,
                SnapshotsWatchRequest {
                    requests: vec![request],
                    ..Default::default()
                },
            )
            .await?;
            assert_eq!(updates.next().await.unwrap()?.updates[0].envelope.as_ref().unwrap().revision, 0);

            // Admitted Samples Reach the Live Plot Once the Storage Writer Saves Them.
            host.store
                .append_samples(
                    "execution",
                    &(0..128)
                        .map(|index| Sample {
                            stream: "readings".into(),
                            source_ns: index * 1_000_000,
                            row: Reading { value: index as u64 }.encode_to_vec(),
                            ..Default::default()
                        })
                        .collect::<Vec<_>>(),
                )
                .await?;
            let update = updates.next().await.unwrap()?;
            let envelope = update.updates[0].envelope.as_ref().unwrap();
            assert_eq!(envelope.revision, host.store.metadata("execution")?.frontier);
            assert_eq!(envelope.payload.as_ref().unwrap().series[0].raw_points, 128);
            drop(updates);
            host.shutdown().await?;
            Ok(())
        }))
    }

    #[test]
    fn shutdown_cancels_an_in_flight_freeze_and_the_next_download_creates_the_report() -> Result<(), Box<dyn Error>> {
        credentials::run(Box::pin(async {
            // Seal a Run Before Its Report Is Frozen
            let root = credentials::tempdir()?;
            let (settings, operations) = test_settings();
            let host = Host::open(root.path(), settings.clone(), operations.clone()).await?;
            host.store.create(&test_execution())?;
            host.store.close("execution", Termination::Completed, ExecutionOutcome::default()).await?;
            host.store.seal("execution", Default::default())?;

            // Shut Down While Report Admission Holds the Seal's Freeze in Flight
            let context = host.assembly.as_ref().unwrap().context.clone();
            let admitted = context.reports.admit("execution").await;
            let settled = host.executions.admitted_work()?;
            let freezing = tokio::spawn({
                let context = context.clone();
                async move { reports::create::freeze(&context, "execution").await.map(|_| ()) }
            });
            while host.executions.admitted_work()? == settled {
                tokio::task::yield_now().await;
            }
            host.shutdown().await?;
            assert!(matches!(freezing.await?, Err(dokime_operations::Error::Cancelled(_))));
            drop(admitted);
            drop((context, host));

            // The Next Download Creates the Report Once
            let host = Host::open(root.path(), settings, operations).await?;
            assert!(host.report("execution").await?.is_none());
            let download = ReportsCreateRequest {
                subject: Some(ReportSubject {
                    kind: Some(report_subject::Kind::Execution("execution".into())),
                }),
                request_id: "download".into(),
            };
            let created = reports::create::handle(&host.assembly.as_ref().unwrap().context, download).await?;
            assert_eq!(host.report("execution").await?.and_then(|report| report.file), created.file);
            host.shutdown().await?;
            Ok(())
        }))
    }

    #[test]
    fn scoped_commands_recover_in_bounded_pages_and_replay_admission() -> Result<(), Box<dyn Error>> {
        credentials::run(Box::pin(async {
            // Open a Native Command Owner With One-Row Pages.
            let root = credentials::tempdir()?;
            let installation = credentials::tempdir()?;
            let settings = HostSettings {
                installation: Some(installation.path().to_path_buf()),
                placement: PlacementSettings {
                    reconnect_delay: Duration::from_secs(1),
                    stream_window: NonZeroUsize::new(8).unwrap(),
                    interval_window: crate::INTERVAL_WINDOW,
                    interval_lag: crate::INTERVAL_LAG,
                    message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
                    plugin_load: crate::PLUGIN_LOAD,
                },
                storage: storage_defaults(),
                clock: Arc::new(ControlledClock::new(1_000_000_000)),
                capture: CaptureSettings::default(),
                credentials: credentials::namespace(),
            };
            let operations = ClientSettings {
                read_timeout: crate::PLUGINS_TIMEOUT,
                mutation_timeout: crate::PLUGINS_TIMEOUT,
                watch_timeout: UNBOUNDED,
                max_cases: 2,
                page_items: 1,
                message_bytes: settings.placement.message_bytes.get(),
                stream_buffer: settings.placement.stream_window.get(),
            };
            let host = Host::open(root.path(), settings.clone(), operations.clone()).await?;
            let context = &host.assembly.as_ref().unwrap().context;

            // Preserve Admission Bytes and Cuts While Advancing Every Command.
            let phases = [
                ExecutionCommandPhase::Accepted,
                ExecutionCommandPhase::Dispatching,
                ExecutionCommandPhase::Running,
                ExecutionCommandPhase::Completed,
                ExecutionCommandPhase::Interrupted,
            ];
            let mut admissions = Vec::new();
            for (index, phase) in phases.into_iter().enumerate() {
                let command = ExecutionCommandReceipt {
                    request_id: format!("request-{index}"),
                    execution_id: format!("execution-{index}"),
                    command_id: "command".into(),
                    action: ExecutionCommandAction::Next as i32,
                    phase: ExecutionCommandPhase::Accepted as i32,
                    accepted_at: Some(Timestamp { seconds: 1, nanos: 0 }),
                    ..Default::default()
                };
                let receipt = commands::save(context, &command).await?;
                let (held, at) = commands::read(context, &command.execution_id, &command.command_id, None).await?;
                assert_eq!(held, Some(command.clone()));
                let mut advanced = command.clone();
                advanced.phase = phase as i32;
                commands::save(context, &advanced).await?;
                let (held, _) = commands::read(context, &command.execution_id, &command.command_id, Some(at)).await?;
                assert_eq!(held, Some(command.clone()));
                assert_eq!(commands::receipt(context, &command.execution_id, &command.command_id).await?.durable_at, receipt.durable_at);
                admissions.push((command, phase, receipt));
            }

            // Restart and Recover All Pages Without Replacing Completed Commands.
            host.shutdown().await?;
            drop(host);
            let host = Host::open(root.path(), settings.clone(), operations.clone()).await?;
            let context = &host.assembly.as_ref().unwrap().context;
            for (command, phase, admission) in &admissions {
                let (recovered, _) = commands::read(context, &command.execution_id, &command.command_id, None).await?;
                let recovered = recovered.unwrap();
                let expected = match phase {
                    ExecutionCommandPhase::Accepted | ExecutionCommandPhase::Dispatching | ExecutionCommandPhase::Running => {
                        ExecutionCommandPhase::Interrupted
                    }
                    phase => *phase,
                };
                assert_eq!(recovered.phase, expected as i32);
                assert_eq!(recovered.accepted_at, command.accepted_at);
                let replay = commands::receipt(context, &command.execution_id, &command.command_id).await?;
                assert_eq!(replay.durable_at, admission.durable_at);
                assert_eq!(replay.accepted_at, admission.accepted_at);
                assert!(replay.completed);
                assert_eq!(replay.request_id, command.request_id);
            }

            // Refuse the Superseded Envelope Without Removing Its Root or Bytes.
            let legacy = vec![8, 1, 18, 2, 255, 0];
            let key = "execution-command/legacy";
            administration::replace(context, key, Scope::Execution("legacy").identifier()?, Vec::new(), "legacy", legacy.clone()).await?;
            let refused = commands::recover(context, Timestamp { seconds: 2, nanos: 0 }).await;
            assert!(matches!(refused, Err(dokime_operations::Error::Precondition(_))));
            assert_eq!(administration::read(context, key, &[], None).await?.payload, legacy);
            host.shutdown().await?;
            drop(host);
            assert!(Host::open(root.path(), settings, operations).await.is_err());
            assert!(root.path().join("evidence/storage.sqlite3").is_file());
            Ok(())
        }))
    }

    #[test]
    fn host_plugin_launcher_stays_ready_while_collections_publish() -> Result<(), Box<dyn Error>> {
        credentials::run(Box::pin(async {
            tokio::time::timeout(crate::PLUGINS_TIMEOUT, async {
                // Start the Shipped Plugin With the Product Launcher on Fresh Storage.
                let root = credentials::tempdir()?;
                let installation = credentials::tempdir()?;
                // Cargo's Build Directory Layout Nests Test Binaries at Varying Depths Below the Profile Directory.
                let test = env::current_exe()?;
                let Some(executable) =
                    test.ancestors().map(|directory| directory.join(format!("plugin-host{EXE_SUFFIX}"))).find(|path| path.is_file())
                else {
                    return Err("Build the Shipped Plugin With mise run build -- --package plugin-host".into());
                };
                let message_bytes = NonZeroUsize::new(4 * 1024 * 1024).unwrap();
                let stream_window = NonZeroUsize::new(8).unwrap();
                let settings = HostSettings {
                    installation: Some(installation.path().to_path_buf()),
                    placement: PlacementSettings {
                        reconnect_delay: Duration::from_secs(1),
                        stream_window,
                        interval_window: crate::INTERVAL_WINDOW,
                        interval_lag: crate::INTERVAL_LAG,
                        message_bytes,
                        plugin_load: crate::PLUGIN_LOAD,
                    },
                    storage: storage_defaults(),
                    clock: Arc::new(WallClock),
                    capture: CaptureSettings::default(),
                    credentials: credentials::namespace(),
                };
                let mut plugin = PluginProcess::start(&executable, true, &settings.placement).await?;
                let host = Host::open(
                    root.path(),
                    settings,
                    ClientSettings {
                        read_timeout: crate::PLUGINS_TIMEOUT,
                        mutation_timeout: crate::PLUGINS_TIMEOUT,
                        watch_timeout: UNBOUNDED,
                        max_cases: 1000,
                        page_items: 500,
                        message_bytes: message_bytes.get(),
                        stream_buffer: stream_window.get(),
                    },
                )
                .await?;
                let admitted = host.add_remote("host", plugin.endpoint()).await?;
                host.await_plugin_ready(&admitted).await?;

                // Observe Two Consecutive Collection Ticks, Without Running a Control.
                let runtime = &host.assembly.as_ref().unwrap().runtime;
                let stream = runtime
                    .streams
                    .current_publication("host.network_probe")
                    .ok_or("Observe Host Network Probe: Admit the Collection Stream")?;
                let mut rows = stream.watch();
                for _ in 0..2 {
                    let row = rows.next().await.ok_or("Observe Host Network Probe: Keep the Collection Publication Open")?;
                    let Item::Row(row) = row else {
                        return Err("Observe Host Network Probe: Resolve the Stream Gap".into());
                    };
                    assert!(!row.value.payload.is_empty());
                    assert!(row.value.published_unix_micros.is_some());
                    assert_eq!(host.entry_state(&admitted)?, PluginState::Ready);
                }

                // Release Demand and Join Only the Host and Child This Story Started.
                drop(rows);
                host.shutdown().await?;
                plugin.close().await?;
                Ok::<(), Box<dyn Error>>(())
            })
            .await?
        }))
    }

    #[test]
    fn private_server_admits_only_its_credential() -> Result<(), Box<dyn Error>> {
        credentials::run(Box::pin(async {
            // Start a Private Host the Way the Desktop Does.
            let root = credentials::tempdir()?;
            let message_bytes = NonZeroUsize::new(4 * 1024 * 1024).unwrap();
            let stream_window = NonZeroUsize::new(8).unwrap();
            let server = super::serve_private(
                root.path(),
                HostSettings {
                    installation: None,
                    placement: PlacementSettings {
                        reconnect_delay: Duration::from_secs(1),
                        stream_window,
                        interval_window: crate::INTERVAL_WINDOW,
                        interval_lag: crate::INTERVAL_LAG,
                        message_bytes,
                        plugin_load: crate::PLUGIN_LOAD,
                    },
                    storage: storage_defaults(),
                    clock: Arc::new(WallClock),
                    capture: CaptureSettings::default(),
                    credentials: credentials::namespace(),
                },
                ClientSettings {
                    read_timeout: crate::PLUGINS_TIMEOUT,
                    mutation_timeout: crate::PLUGINS_TIMEOUT,
                    watch_timeout: UNBOUNDED,
                    max_cases: 1000,
                    page_items: 500,
                    message_bytes: message_bytes.get(),
                    stream_buffer: stream_window.get(),
                },
            )
            .await?;
            assert!(server.endpoint().ip().is_loopback());
            let credential = server.credential().expect("a private server has a credential").clone();
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(
                channel,
                dokime_client_internal::ClientSettings {
                    transfer: StorageTransferSettings { chunk_bytes: Some(1024) },
                    retained_bytes: message_bytes,
                    message_bytes,
                    input_items: stream_window,
                    input_bytes: message_bytes,
                },
            )?;
            let status = |authorization: Option<&str>| {
                let mut context = dokime_client_internal::CallOptions::default();
                if let Some(authorization) = authorization {
                    context.metadata.insert("authorization", authorization.parse().unwrap());
                }
                client.status.get_with(dokime_client_internal::StatusGetOptions { context })
            };

            // Another Local Process Without the Credential, or With a Wrong One, Is Refused.
            assert_eq!(status(None).await.unwrap_err().code(), tonic::Code::Unauthenticated);
            assert_eq!(status(Some("Bearer 00")).await.unwrap_err().code(), tonic::Code::Unauthenticated);

            // The Desktop's Own Session Is Admitted.
            assert!(status(Some(credential.authorization().as_str())).await.is_ok());
            drop(client);
            server.close().await?;
            Ok(())
        }))
    }

    #[test]
    fn client_wrapper_watches_settle_on_disconnect_and_host_stop() -> Result<(), Box<dyn Error>> {
        credentials::run(Box::pin(async {
            // Start an Isolated Host and Observe Every Relayed Watch Opening.
            let root = credentials::tempdir()?;
            let message_bytes = NonZeroUsize::new(4 * 1024 * 1024).unwrap();
            let stream_window = NonZeroUsize::new(8).unwrap();
            let server = serve(
                "127.0.0.1:0".parse()?,
                root.path(),
                HostSettings {
                    installation: None,
                    placement: PlacementSettings {
                        reconnect_delay: Duration::from_secs(1),
                        stream_window,
                        interval_window: crate::INTERVAL_WINDOW,
                        interval_lag: crate::INTERVAL_LAG,
                        message_bytes,
                        plugin_load: crate::PLUGIN_LOAD,
                    },
                    storage: storage_defaults(),
                    clock: Arc::new(WallClock),
                    capture: CaptureSettings::default(),
                    credentials: credentials::namespace(),
                },
                ClientSettings {
                    read_timeout: crate::PLUGINS_TIMEOUT,
                    mutation_timeout: crate::PLUGINS_TIMEOUT,
                    watch_timeout: UNBOUNDED,
                    max_cases: 1000,
                    page_items: 500,
                    message_bytes: message_bytes.get(),
                    stream_buffer: stream_window.get(),
                },
            )
            .await?;
            let watches = server.host.assembly.as_ref().unwrap().client_watches.clone();
            let channel = Endpoint::from_shared(format!("http://{}", server.endpoint()))?.connect().await?;
            let client = Client::from_channel(
                channel,
                dokime_client_internal::ClientSettings {
                    transfer: StorageTransferSettings { chunk_bytes: Some(1024) },
                    retained_bytes: message_bytes,
                    message_bytes,
                    input_items: stream_window,
                    input_bytes: message_bytes,
                },
            )?;
            let mut status = client.status.watch().await?;
            let mut logs = client.status.logs.watch(4096, 16).await?;
            let mut traces = client.status.trace_events.watch(4096, 16).await?;
            let mut plugins = client.plugins.watch().await?;
            assert!(status.next().await?.is_some());
            assert!(logs.next().await?.is_some());
            assert!(traces.next().await?.is_some());
            assert!(plugins.next().await?.is_some());
            assert_eq!(watches.active.borrow().len(), 4);

            // Dropping Every Client Observation Releases Its Transport Subscription.
            drop((status, logs, traces, plugins));
            watches.settle().await?;
            assert!(watches.active.borrow().is_empty());

            // Host Stop Ends All Four Watches Cleanly and Joins Their Native Children.
            let mut status = client.status.watch().await?;
            let mut logs = client.status.logs.watch(4096, 16).await?;
            let mut traces = client.status.trace_events.watch(4096, 16).await?;
            let mut plugins = client.plugins.watch().await?;
            assert!(status.next().await?.is_some());
            assert!(logs.next().await?.is_some());
            assert!(traces.next().await?.is_some());
            assert!(plugins.next().await?.is_some());
            let drain = async {
                while status.next().await?.is_some() {}
                while logs.next().await?.is_some() {}
                while traces.next().await?.is_some() {}
                while plugins.next().await?.is_some() {}
                Ok::<(), Box<dyn Error>>(())
            };
            let (closed, drained) = tokio::join!(server.close(), drain);
            closed?;
            drained?;
            assert!(watches.active.borrow().is_empty());
            Ok(())
        }))
    }
}
