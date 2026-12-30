/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Desktop Execution Host Connection

/* === Modules === */

pub(crate) mod pairing;

/* === Re-Exports === */

pub use dokime_sdk::Pairing;

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeSet, HashMap},
    future::Future,
    path::Path,
    sync::Arc,
    time::Duration,
};

// Third Party Imports
use harmos::sdk::client::Watching;
use harmos_protocol::model;
use tokio::sync::Mutex;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use tonic::metadata::{Ascii, MetadataValue};
use tonic::{Code, Request, Status, transport::Endpoint};

// Local Imports

use dokime_client_internal::BackendOverviewGetOptions;
use dokime_client_internal::OperationsListOptions;
use dokime_client_internal::StatusGetOptions;
use dokime_sdk::StorageTransferSettings;

use super::ConnectionTarget;
use dokime_client_internal::{CallOptions, PluginsWatchOptions};
use dokime_runtime::{failure_text, status_failure};
use harmos_protocol::host::PluginEntry;

use dokime_runtime::services::LocalCredential;
use dokime_runtime::{HostSettings, services};

#[cfg(test)]
use dokime_runtime::ControlledClock;

#[cfg(not(test))]
use dokime_runtime::services::WallClock;

use dokime_client_internal::host::StatusGetResponse;
use dokime_client_internal::{Client, ClientSettings};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Configuration Is Supplied By The Desktop's Settings Owner.
#[derive(Clone)]
pub struct ConnectionSettings {
    pub host: HostSettings,
    pub services: services::ClientSettings,
    pub client: ClientSettings,
    pub connect_timeout: Duration,
}

/// One SDK Connection. Leases And Watches End With Their Connection Generation.
#[derive(Clone)]
pub struct Session {
    client: Box<Client>,
    pairing: Option<Arc<Pairing>>,
    local_credential: Option<LocalCredential>,
    authorization: Option<MetadataValue<Ascii>>,
    endpoint: String,
    identity: StatusGetResponse,
    product_epoch: String,
    methods: Vec<String>,
    cancellation: CancellationToken,
    watches: Arc<Mutex<JoinSet<()>>>,
    read_timeout: Duration,
}

/// The Desktop Owns Only The Host It Embeds, Never An Attached Host.
pub struct Connection {
    session: Option<Session>,
    server: Option<services::Server>,
    settings: ConnectionSettings,
}

/* === Enums === */

/// How a Session Proves Itself: the Desktop's Own Bearer (or None for an Open Local Host), or a Pairing.
enum Access {
    Local(Option<LocalCredential>),
    Paired(Arc<Pairing>),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Connect to Host: {0}; select a loopback HTTP endpoint or import a pinned .pair file")]
    Target(String),

    #[error("Connect to Host: {0}; check the endpoint and import a new pairing if its certificate changed")]
    Transport(#[from] tonic::transport::Error),

    #[error("Host Request Failed: {}", crate::client::reason(.0))]
    Rpc(#[from] Status),

    #[error("Start Local Host: {0}")]
    Host(#[from] dokime_runtime::Error),

    #[error("Connect to Host: the host identity changed; import its current pairing")]
    IdentityChanged,

    #[error("Connect to Host: readiness omitted the host identity or history; inspect host diagnostics and retry")]
    IncompleteIdentity,

    #[error("Host Connection Changed; Retry the Action on the Current Connection")]
    Superseded,

    #[error("Connect to a Host Before Performing This Action")]
    Disconnected,
}

/* === Traits === */

/* === Implementations === */

impl ConnectionSettings {
    fn validate(&self) -> Result<(), Error> {
        if self.connect_timeout.is_zero() {
            return Err(Error::Target("configure a positive connection timeout".into()));
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub(crate) async fn join(&self) {
        self.cancel();
        let mut watches = self.watches.lock().await;
        while watches.join_next().await.is_some() {}
    }

    pub(crate) async fn connect_target(target: &ConnectionTarget, settings: &ConnectionSettings) -> Result<Self, Error> {
        match target {
            super::ConnectionTarget::Local { endpoint, credential } => {
                validate_local(endpoint)?;
                Self::connect(endpoint, Access::Local(credential.clone()), settings).await
            }
            super::ConnectionTarget::Remote { pairing_file } => {
                let pairing = Arc::new(pairing::read(Path::new(pairing_file))?);
                let mut failure = None;
                for endpoint in &pairing.endpoints {
                    match Self::connect(endpoint, Access::Paired(pairing.clone()), settings).await {
                        Ok(session) => return Ok(session),
                        Err(error @ Error::Transport(_)) => failure = Some(error),
                        Err(error) => return Err(error),
                    }
                }
                Err(failure.expect("validated pairing endpoints"))
            }
        }
    }

    pub fn call_options(&self) -> Result<CallOptions, Error> {
        let mut options = CallOptions::default();
        if let Some(authorization) = &self.authorization {
            options.metadata.insert("authorization", authorization.clone());
        }
        Ok(options)
    }

    pub(crate) fn with_timeout(&self, timeout: Duration) -> Self {
        let mut session = self.clone();
        session.read_timeout = timeout;
        session
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The Bearer of the Desktop's Own Host, When This Session Belongs to It.
    pub fn local_credential(&self) -> Option<&LocalCredential> {
        self.local_credential.as_ref()
    }

    pub fn identity(&self) -> &StatusGetResponse {
        &self.identity
    }

    pub(crate) fn methods(&self) -> &[String] {
        &self.methods
    }

    pub(crate) fn product_epoch(&self) -> &str {
        &self.product_epoch
    }

    pub fn cancellation(&self) -> CancellationToken {
        self.cancellation.clone()
    }

    /// Generated Library Roots Accept Metadata On Each Request.
    pub fn request<T>(&self, message: T) -> Result<Request<T>, Error> {
        let mut request = Request::new(message);
        request.set_timeout(self.read_timeout);
        if let Some(authorization) = &self.authorization {
            request.metadata_mut().insert("authorization", authorization.clone());
        }
        Ok(request)
    }

    pub async fn execute<T>(&self, operation: &str, action: impl Future<Output = Result<T, Status>>) -> Result<T, Error> {
        let result = tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(Error::Superseded),
            result = action => result.map_err(Error::from),
        };
        if self.cancellation.is_cancelled() {
            return Err(Error::Superseded);
        }
        if let Err(Error::Rpc(status)) = &result {
            log_failure(operation, status.code(), &status_failure(status), "");
        }
        result
    }

    pub(crate) async fn observe_plugins(&self) -> Result<(), Error> {
        use harmos_protocol::host::{plugin_change, plugins_watch_response};
        let observer = self.clone();
        let options = PluginsWatchOptions {
            context: self.call_options()?,
            ..Default::default()
        };
        let mut tasks = self.watches.lock().await;
        if self.cancellation.is_cancelled() {
            return Err(Error::Superseded);
        }
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let mut failures = HashMap::new();
            loop {
                let open = observer.client.plugins.watch_with(options.clone());
                let mut watch = match observer.execute("Plugins.Watch", Watch::open(open)).await {
                    Ok(watch) => watch,
                    Err(_) => return,
                };
                loop {
                    let event = tokio::select! {
                        biased;
                        _ = observer.cancellation.cancelled() => return,
                        event = watch.next() => event,
                    };
                    let event = match event {
                        Ok(Some(event)) => event.event,
                        Ok(None) => return,
                        Err(status) if status.code() == Code::DeadlineExceeded => break,
                        Err(status) => {
                            log_failure("Plugins.Watch", status.code(), &status_failure(&status), "");
                            tokio::select! {
                                _ = observer.cancellation.cancelled() => return,
                                _ = tokio::time::sleep(Duration::from_secs(1)) => break,
                            }
                        }
                    };
                    let entries = match event {
                        Some(plugins_watch_response::Event::Snapshot(snapshot)) => {
                            failures.retain(|name, _| snapshot.entries.iter().any(|entry| entry.name == *name));
                            snapshot.entries
                        }
                        Some(plugins_watch_response::Event::Change(change)) => match change.kind {
                            Some(plugin_change::Kind::Entry(entry)) => vec![entry],
                            Some(plugin_change::Kind::Deleted(name)) => {
                                failures.remove(&name);
                                continue;
                            }
                            None => continue,
                        },
                        Some(plugins_watch_response::Event::ResyncRequired(_)) => break,
                        None => continue,
                    };
                    for entry in entries {
                        log_plugin_failure(&entry, &mut failures);
                    }
                }
            }
        });
        Ok(())
    }

    async fn connect(endpoint: &str, access: Access, settings: &ConnectionSettings) -> Result<Self, Error> {
        let (pairing, local_credential) = match access {
            Access::Local(credential) => (None, credential),
            Access::Paired(pairing) => (Some(pairing), None),
        };
        let authorization = match (&pairing, &local_credential) {
            (Some(pairing), _) => Some(pairing::authorization(pairing)?),
            (None, Some(credential)) => {
                Some(credential.authorization().parse().map_err(|_| Error::Target("local credential is invalid".into()))?)
            }
            (None, None) => None,
        };
        let mut transport = Endpoint::from_shared(endpoint.to_owned())?.connect_timeout(settings.connect_timeout);
        if let Some(pairing) = &pairing {
            transport = transport.tls_config(tonic::transport::ClientTlsConfig::new().ca_certificate(
                tonic::transport::Certificate::from_pem(pairing.certificate_pem.as_deref().unwrap_or_default().as_bytes()),
            ))?;
        }
        let channel = transport.connect().await?;
        let client = Client::from_channel(channel.clone(), settings.client)?;
        let mut session = Self {
            client: Box::new(client),
            pairing,
            local_credential,
            authorization,
            endpoint: endpoint.to_owned(),
            identity: Default::default(),
            product_epoch: String::new(),
            methods: Vec::new(),
            cancellation: CancellationToken::new(),
            watches: Arc::new(Mutex::new(JoinSet::new())),
            read_timeout: settings.services.read_timeout,
        };
        let options = StatusGetOptions { context: session.call_options()? };
        let reply = session.execute("Status.Get", session.client.status.get_with(options)).await?;
        let identity = reply.status.as_ref().and_then(|status| status.identity.as_ref()).ok_or(Error::IncompleteIdentity)?;
        let history = reply.resolved_at.as_ref().and_then(|position| position.history.as_ref()).ok_or(Error::IncompleteIdentity)?;
        if identity.host_id.is_empty() || history.store.is_empty() || history.epoch.is_empty() {
            return Err(Error::IncompleteIdentity);
        }
        if let Some(pairing) = &session.pairing
            && identity.host_id != pairing.backend_identifier
        {
            return Err(Error::IdentityChanged);
        }
        session.identity = reply;
        let options = BackendOverviewGetOptions {
            context: session.call_options()?,
            ..Default::default()
        };
        let overview = session.execute("Backend.Overview.Get", session.client.backend.overview.get_with(options)).await?;
        session.product_epoch = overview.overview.filter(|value| !value.session_id.is_empty()).ok_or(Error::IncompleteIdentity)?.session_id;
        let mut methods = BTreeSet::new();
        let options = OperationsListOptions { context: session.call_options()? };
        let catalog = session.execute("Operations.List", session.client.operations.list_with(options)).await?;
        let mut retained_bytes = 0usize;
        for operation in catalog.into_iter().filter(|operation| operation.grpc_available) {
            if let Some(grpc) = operation.contract.and_then(|contract| contract.grpc) {
                let path = format!("/{}.{}/{}", grpc.package, grpc.service, grpc.method);
                retained_bytes = retained_bytes.saturating_add(path.len());
                methods.insert(path);
            }
        }
        if retained_bytes > settings.client.retained_bytes.get() {
            return Err(Status::resource_exhausted("Discover Host Operations: Catalog Exceeds the Connection Retention Budget").into());
        }
        session.methods = methods.into_iter().collect();
        Ok(session)
    }
}

impl Connection {
    pub fn new(settings: ConnectionSettings) -> Result<Self, Error> {
        settings.validate()?;
        Ok(Self { session: None, server: None, settings })
    }

    pub fn session(&self) -> Result<Session, Error> {
        self.session.clone().ok_or(Error::Disconnected)
    }

    pub fn is_embedded(&self) -> bool {
        self.server.is_some()
    }

    pub async fn start(&mut self, root: &Path) -> Result<Session, Error> {
        self.close().await?;
        let server = Box::pin(services::serve_private(root, self.settings.host.clone(), self.settings.services.clone())).await?;
        let endpoint = format!("http://{}", server.endpoint());
        let result = Session::connect(&endpoint, Access::Local(server.credential().cloned()), &self.settings).await;
        match result {
            Ok(session) => {
                if let Some(status) = crate::app::HOST_STATUS.get() {
                    let _ = status.reload(Some(server.status().layer()));
                }
                self.server = Some(server);
                self.session = Some(session.clone());
                // Request failures are recorded by execute; observation is background work.
                let _ = session.observe_plugins().await;
                Ok(session)
            }
            Err(error) => {
                server.close().await?;
                Err(error)
            }
        }
    }

    /// Attach to a Host on This Machine; a Desktop-Owned Host Admits Only Callers Holding Its `credential`.
    pub async fn attach_local(&mut self, endpoint: &str, credential: Option<LocalCredential>) -> Result<Session, Error> {
        validate_local(endpoint)?;
        self.close().await?;
        let session = Session::connect(endpoint, Access::Local(credential), &self.settings).await?;
        self.session = Some(session.clone());
        Ok(session)
    }

    pub async fn attach_remote(&mut self, pairing: Pairing) -> Result<Session, Error> {
        pairing::validate(&pairing)?;
        self.close().await?;
        let pairing = Arc::new(pairing);
        let mut failure = None;
        for endpoint in &pairing.endpoints {
            match Session::connect(endpoint, Access::Paired(pairing.clone()), &self.settings).await {
                Ok(session) => {
                    self.session = Some(session.clone());
                    return Ok(session);
                }
                Err(error @ Error::Transport(_)) => failure = Some(error),
                Err(error) => return Err(error),
            }
        }
        Err(failure.expect("validated pairing has an endpoint"))
    }

    pub async fn close(&mut self) -> Result<(), Error> {
        if let Some(session) = self.session.take() {
            session.cancellation.cancel();
            let mut watches = session.watches.lock().await;
            while watches.join_next().await.is_some() {}
        }
        if let Some(server) = self.server.take() {
            server.close().await?;
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(session) = self.session.take() {
            session.cancellation.cancel();
        }
    }
}

/* === Public Functions === */

pub(crate) fn desktop_settings() -> ConnectionSettings {
    use dokime_runtime::{HostSettings, PlacementSettings};
    use std::num::NonZeroUsize;
    let message_bytes = NonZeroUsize::new(super::FRAME_BYTES as usize).expect("desktop frame bound");
    let stream_buffer = NonZeroUsize::new(8).expect("desktop stream buffer");

    #[cfg(test)]
    let clock: Arc<dyn dokime_runtime::SchedulerClock> = if std::env::var_os("DOKIME_WORKSPACE_TEST").is_some() {
        Arc::new(dokime_runtime::services::WallClock)
    } else {
        Arc::new(ControlledClock::new(0))
    };

    #[cfg(not(test))]
    let clock = Arc::new(WallClock);

    #[cfg(test)]
    let credentials = dokime_test_support::credentials::namespace();

    #[cfg(not(test))]
    let credentials =
        dokime_runtime::CredentialNamespace::configured(None).expect("Start the Desktop: Correct DOKIME_CREDENTIAL_NAMESPACE");

    ConnectionSettings {
        host: HostSettings {
            installation: None,
            credentials,
            capture: dokime_runtime::CaptureSettings::default(),
            storage: dokime_runtime::storage_defaults(),
            clock,
            placement: PlacementSettings {
                reconnect_delay: Duration::from_millis(25),
                stream_window: stream_buffer,
                interval_window: dokime_runtime::INTERVAL_WINDOW,
                interval_lag: dokime_runtime::INTERVAL_LAG,
                message_bytes,
                plugin_load: dokime_runtime::PLUGIN_LOAD,
            },
        },
        services: services::ClientSettings {
            read_timeout: Duration::from_secs(30),
            mutation_timeout: Duration::from_secs(30),
            watch_timeout: WATCH_TIMEOUT,
            max_cases: 1000,
            page_items: 1000,
            message_bytes: message_bytes.get(),
            stream_buffer: stream_buffer.get(),
        },
        client: ClientSettings {
            transfer: StorageTransferSettings { chunk_bytes: Some(64 * 1024) },
            retained_bytes: NonZeroUsize::new(64 * 1024 * 1024).expect("desktop retained bytes"),
            message_bytes,
            input_items: stream_buffer,
            input_bytes: message_bytes,
        },
        connect_timeout: Duration::from_secs(30),
    }
}

/// The longest a host watch runs before the host ends it; watchers reopen at that point.
pub(crate) const WATCH_TIMEOUT: Duration = Duration::from_secs(3600);

pub(crate) fn reopen<T>(live: bool, reply: &Result<T, Status>) -> bool {
    live && matches!(reply, Err(status) if status.code() == Code::DeadlineExceeded)
}

pub(crate) struct Watch<T> {
    opened: Instant,
    stream: Watching<T>,
}

impl<T: Send + 'static> Watch<T> {
    pub(crate) async fn open(open: impl Future<Output = Result<Watching<T>, Status>>) -> Result<Self, Status> {
        let opened = Instant::now();
        let stream = throttle(opened, open.await).await?;
        Ok(Self { opened, stream })
    }

    pub(crate) async fn next(&mut self) -> Result<Option<T>, Status> {
        watch_reply(self.opened, self.stream.next().await).await
    }
}

/// Hosts may finish cleanly or send a transport error near the hourly deadline; both reopen.
async fn watch_reply<T>(opened: Instant, reply: Result<Option<T>, Status>) -> Result<Option<T>, Status> {
    let ended = matches!(&reply, Ok(None) | Err(_)) && opened.elapsed() + Duration::from_secs(60) >= WATCH_TIMEOUT;
    if ended {
        return Err(Status::deadline_exceeded("Watch ended"));
    }
    throttle(opened, reply).await
}

/// Limit rapid deadline retries to one per second.
async fn throttle<T>(opened: Instant, reply: Result<T, Status>) -> Result<T, Status> {
    if matches!(&reply, Err(status) if status.code() == Code::DeadlineExceeded) && opened.elapsed() < Duration::from_secs(1) {
        tokio::time::sleep_until(opened + Duration::from_secs(1)).await;
    }
    reply
}

/* === Private Functions === */

fn log_plugin_failure(entry: &PluginEntry, seen: &mut HashMap<String, (u64, model::Failure)>) -> bool {
    let Some(failure) = &entry.failure else {
        seen.remove(&entry.name);
        return false;
    };
    let identity = (entry.activation, failure.clone());
    if seen.get(&entry.name) == Some(&identity) {
        return false;
    }
    seen.insert(entry.name.clone(), identity);
    let code = match failure.classification() {
        model::Classification::Refused => Code::FailedPrecondition,
        model::Classification::Cancelled => Code::Cancelled,
        model::Classification::TimedOut => Code::DeadlineExceeded,
        _ => Code::Internal,
    };
    log_failure("Plugins.Watch", code, failure, &entry.name);
    true
}

fn log_failure(operation: &str, code: Code, failure: &model::Failure, plugin: &str) {
    let mut current = Some(failure);
    let mut plugin = plugin;
    while let Some(cause) = current {
        if plugin.is_empty() {
            plugin = &cause.plugin;
        }
        current = cause.cause.as_deref();
    }
    let expected = failure.code == "settings_not_ready"
        || matches!(
            failure.classification(),
            model::Classification::Refused | model::Classification::Cancelled | model::Classification::TimedOut
        );
    if !expected && matches!(code, Code::Internal | Code::Unknown | Code::DataLoss) {
        tracing::error!(operation, failure_operation = %failure.operation, code = code as i32, classification = failure.classification().as_str_name(), failure_code = %failure.code, message = %failure_text(failure), plugin);
    } else {
        tracing::warn!(operation, failure_operation = %failure.operation, code = code as i32, classification = failure.classification().as_str_name(), failure_code = %failure.code, message = %failure_text(failure), plugin);
    }
}

pub(super) fn validate_local(endpoint: &str) -> Result<(), Error> {
    let url = url::Url::parse(endpoint).map_err(|error| Error::Target(error.to_string()))?;
    let loopback = match url.host() {
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        Some(url::Host::Domain("localhost")) => true,
        _ => false,
    };
    if url.scheme() != "http"
        || !loopback
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port().is_none()
    {
        return Err(Error::Target("use http://localhost:PORT without credentials, a path or query".into()));
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{log_failure, log_plugin_failure};

    #[tokio::test(start_paused = true)]
    async fn watch_deadlines_reopen_and_throttle_immediate_repeats() {
        use tokio::time::{Duration, Instant, advance};

        let opened = Instant::now();
        advance(super::WATCH_TIMEOUT).await;
        let deadline = Instant::now();
        let reply = super::watch_reply::<()>(opened, Ok(None)).await;
        assert!(super::reopen(true, &reply));
        assert!(!super::reopen(false, &reply));
        assert_eq!(reply.unwrap_err().code(), Code::DeadlineExceeded);
        assert_eq!(Instant::now(), deadline);
        for _ in 0..2 {
            let opened = Instant::now();
            assert_eq!(super::watch_reply(opened, Ok(Some(7))).await.unwrap(), Some(7));
            let deadline = tonic::Status::deadline_exceeded("Watch ended");
            let reply = super::watch_reply::<()>(opened, Err(deadline)).await;
            assert!(super::reopen(true, &reply));
            assert_eq!(reply.unwrap_err().code(), Code::DeadlineExceeded);
            assert!(opened.elapsed() >= Duration::from_secs(1));
        }
        let refusal = tonic::Status::permission_denied("denied");
        assert_eq!(super::watch_reply::<()>(Instant::now(), Err(refusal)).await.unwrap_err().code(), Code::PermissionDenied);
    }

    #[tokio::test(start_paused = true)]
    async fn sealed_watches_stop_on_clean_close_and_live_ones_reopen_near_the_deadline() {
        let opened = tokio::time::Instant::now();
        let reply = super::watch_reply::<()>(opened, Ok(None)).await;
        assert!(!super::reopen(false, &reply));
        assert!(!super::reopen(true, &reply));
        assert_eq!(reply.unwrap(), None);
        tokio::time::advance(super::WATCH_TIMEOUT - std::time::Duration::from_secs(30)).await;
        let near = super::watch_reply::<()>(opened, Ok(None)).await;
        assert!(!super::reopen(false, &near));
        assert!(super::reopen(true, &near));
    }
    use harmos_protocol::host::PluginEntry;
    use harmos_protocol::model::Failure;
    use std::collections::HashMap;
    use std::{
        io,
        sync::{Arc, Mutex},
    };
    use tonic::Code;
    use tracing::Level;

    // Keep first registration of the shared error callsite out of the subscriber change.
    static LOG_TEST: Mutex<()> = Mutex::new(());

    #[derive(Clone)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);
    impl io::Write for Buffer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn plugin_failures_log_once_until_recovery_or_replacement() {
        let _guard = LOG_TEST.lock().unwrap();
        let mut seen = HashMap::new();
        let failure = Failure {
            message: "bench_source".into(),
            ..Default::default()
        };
        let mut entry = PluginEntry {
            name: "bench".into(),
            activation: 1,
            failure: Some(failure.clone()),
            ..Default::default()
        };
        assert!(log_plugin_failure(&entry, &mut seen));
        assert!(!log_plugin_failure(&entry, &mut seen));
        entry.revision = vec![1];
        assert!(!log_plugin_failure(&entry, &mut seen));
        entry.failure = None;
        assert!(!log_plugin_failure(&entry, &mut seen));
        entry.failure = Some(failure);
        assert!(log_plugin_failure(&entry, &mut seen));
        entry.activation += 1;
        assert!(log_plugin_failure(&entry, &mut seen));
    }

    #[tokio::test]
    async fn owned_host_keeps_one_observer_across_selection_and_clients() {
        let root = dokime_test_support::credentials::tempdir().unwrap();
        let connection = crate::connection::ConnectionSession::default();
        let owner = crate::native_session::DesktopSession::with_local_backend(
            connection.clone(),
            crate::native_session::backend::Backend::new(root.path().to_owned()),
        );
        let snapshot = owner.select(crate::native_session::BackendSelection::OwnedLocal).await.unwrap();
        let local = owner.local_client().await.unwrap();
        let selected = connection.lease(&snapshot.connection.generation).unwrap().client();
        assert_eq!(local.product_epoch(), selected.product_epoch());
        assert_eq!(local.watches.lock().await.len(), 1);
        assert!(selected.watches.lock().await.is_empty());
        owner.disconnect().await.unwrap();
        assert!(!local.cancellation().is_cancelled());
        assert!(selected.cancellation().is_cancelled());
        assert_eq!(local.watches.lock().await.len(), 1);
        owner.shutdown().await.unwrap();
        assert!(local.cancellation().is_cancelled());
        assert!(local.watches.lock().await.is_empty());
    }

    #[test]
    fn failures_log_structured_fields_without_payloads_at_default_levels() {
        let _guard = LOG_TEST.lock().unwrap();
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let output = Buffer(Arc::clone(&bytes));
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_max_level(Level::WARN)
            .with_writer(move || output.clone())
            .finish();
        let failure = Failure {
            code: "bench_code".into(),
            message: "bench_message".into(),
            action: "bench_action".into(),
            plugin: "bench".into(),
            diagnostics: "private_payload".into(),
            ..Default::default()
        };
        tracing::subscriber::with_default(subscriber, || {
            log_failure("bench.operation", Code::FailedPrecondition, &failure, "");
            log_failure("bench.operation", Code::Internal, &failure, "");
        });
        let text = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.contains("WARN"));
        assert!(text.contains("ERROR"));
        for value in [&failure.code, &failure.message, &failure.action, &failure.plugin] {
            assert!(text.contains(value));
        }
        for field in ["operation=", "code=", "plugin="] {
            assert!(text.contains(field));
        }
        assert!(!text.contains(&failure.diagnostics));
    }
}
