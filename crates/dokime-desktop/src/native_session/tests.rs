/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{fs, path::Path};

// Third Party Imports

// Local Imports
use super::StorageResetReason;
use crate::connection::{ConnectRequest, ConnectionError, ConnectionPhase, ConnectionSession, ConnectionTarget};
use crate::native_session::backend::{self, Backend};
use crate::native_session::storage::StorageRoot;
use crate::native_session::{BackendOwnership, BackendSelection, DesktopSession, DesktopSessionError};
use dokime_client_internal::StatusGetOptions;
use dokime_runtime::services::LocalCredential;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn owner(root: &Path) -> DesktopSession {
    DesktopSession::with_local_backend(ConnectionSession::default(), Backend::new(root.join("store")))
}

/* === Tests === */

#[tokio::test]
async fn shutdown_releases_store() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let connection = ConnectionSession::default();
    let owner = DesktopSession::with_local_backend(connection.clone(), Backend::new(root.path().join("store")));
    let started = owner.select(BackendSelection::OwnedLocal).await.unwrap();
    let endpoint = started.connection.endpoint.clone().unwrap();
    let lease = connection.lease(&started.connection.generation).unwrap();
    assert_eq!(started.ownership, BackendOwnership::OwnedLocal);
    owner.shutdown().await.unwrap();
    assert_eq!(
        lease.execute(std::future::pending::<Result<(), tonic::Status>>()).await,
        Err(crate::connection::ConnectionError::Superseded)
    );
    assert!(connection.lease(&started.connection.generation).is_err());
    let address = endpoint.strip_prefix("http://").unwrap().trim_end_matches('/');
    assert!(tokio::net::TcpStream::connect(address).await.is_err(), "shutdown releases the listener");
    assert!(matches!(owner.select(BackendSelection::OwnedLocal).await, Err(DesktopSessionError::ShuttingDown)));
    let replacement = self::owner(root.path());
    assert_eq!(replacement.select(BackendSelection::OwnedLocal).await.unwrap().ownership, BackendOwnership::OwnedLocal);
    replacement.shutdown().await.unwrap();
}

#[tokio::test]
async fn blocked_store_recovers() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let store = root.path().join("store");
    fs::write(&store, b"occupied").unwrap();
    let owner = owner(root.path());
    assert!(matches!(owner.select(BackendSelection::OwnedLocal).await, Err(DesktopSessionError::Startup { .. })));
    assert_eq!(owner.status().ownership, BackendOwnership::None);
    fs::remove_file(&store).unwrap();
    assert_eq!(owner.select(BackendSelection::OwnedLocal).await.unwrap().ownership, BackendOwnership::OwnedLocal);
    owner.shutdown().await.unwrap();
}

#[tokio::test]
async fn start_reports_phases() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let mut phases = Vec::new();
    let backend = Backend::new(root.path().join("store"));
    let (mut session, endpoint) = backend::start(&backend, |phase| phases.push(phase.to_owned())).await.unwrap();
    assert_eq!(phases, ["starting"]);
    assert!(endpoint.starts_with("http://127.0.0.1:"));
    session.close().await.unwrap();
}

#[tokio::test]
async fn live_owner_refused() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let first = owner(root.path());
    let initial = first.select(BackendSelection::OwnedLocal).await.unwrap();
    let successor = owner(root.path());
    let error = successor.select(BackendSelection::OwnedLocal).await.unwrap_err();
    assert!(matches!(&error, DesktopSessionError::BackendRunning { root: data, .. } if data == &root.path().join("store")));
    let serialized = serde_json::to_value(error).unwrap();
    assert_eq!(serialized["kind"], "backend_running");
    assert_eq!(serialized["root"], root.path().join("store").to_str().unwrap());
    assert_eq!(successor.status().ownership, BackendOwnership::None);
    assert_eq!(successor.status().phase, None);
    let attached = successor.select(attach(initial.connection.endpoint.clone().unwrap(), credential(&first).await)).await.unwrap();
    assert_eq!(attached.ownership, BackendOwnership::Attached);
    assert_eq!(attached.connection.backend.as_ref().unwrap().backend_id, initial.connection.backend.as_ref().unwrap().backend_id);
    successor.disconnect().await.unwrap();
    assert_eq!(first.status().connection.generation, initial.connection.generation);
    first.shutdown().await.unwrap();
    successor.select(BackendSelection::OwnedLocal).await.unwrap();
    successor.shutdown().await.unwrap();
}

#[tokio::test]
async fn failed_start_releases() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let store = root.path().join("store");
    fs::create_dir(&store).unwrap();
    fs::write(store.join("foreign-evidence"), b"preserved").unwrap();
    let log = root.path().join("application.log");
    let failed = DesktopSession::with_local_backend(
        ConnectionSession::default(),
        Backend {
            root: store.clone(),
            log: Some(log.clone()),
        },
    );
    let Err(DesktopSessionError::Startup { diagnostics: Some(diagnostics), .. }) = failed.select(BackendSelection::OwnedLocal).await else {
        panic!("an incompatible root refuses startup");
    };
    assert!(!diagnostics.cause.is_empty());
    assert_eq!(diagnostics.log.as_deref(), log.to_str());
    assert_eq!(fs::read(store.join("foreign-evidence")).unwrap(), b"preserved");
    failed.disconnect().await.unwrap();
    // Refusal Releases the Root Lease Without Modifying Evidence.
    let lease = fs::OpenOptions::new().read(true).write(true).open(store.join("local.lock")).unwrap();
    lease.try_lock().unwrap();
}

#[tokio::test]
async fn overlapping_selection() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let owner = owner(root.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pending_endpoint = format!("http://{}", listener.local_addr().unwrap());
    let first_owner = owner.clone();
    let first = tokio::spawn(async move { first_owner.select(attach(pending_endpoint, None)).await });
    let (_socket, _) = listener.accept().await.unwrap();
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    let result = owner.select(BackendSelection::OwnedLocal).await.unwrap();
    assert_eq!(result.ownership, BackendOwnership::OwnedLocal);
    owner.shutdown().await.unwrap();
    assert_eq!(owner.status().ownership, BackendOwnership::None);
}

#[tokio::test]
async fn backup_and_reset_restarts_the_owned_host() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let store = root.path().join("store");
    let storage = StorageRoot::new(store.clone(), root.path().join("application"));
    let owner = owner(root.path());
    let started = owner.select(BackendSelection::OwnedLocal).await.unwrap();
    fs::write(store.join("operator-evidence"), b"archived").unwrap();
    let credentials = store.join("credentials");
    if cfg!(debug_assertions) {
        fs::create_dir_all(&credentials).unwrap();
        fs::write(credentials.join("key"), b"private").unwrap();
    }
    let archive = root.path().join("backup.zip");
    let reset = owner.backup_and_reset_local_storage(storage, archive.clone()).await.unwrap();
    assert_eq!(reset.ownership, BackendOwnership::OwnedLocal);
    assert_eq!(reset.archive.as_deref(), Some(archive.display().to_string().as_str()));
    assert_ne!(reset.connection.generation, started.connection.generation);
    assert!(!store.join("operator-evidence").exists());
    let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
    let mut evidence = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("operator-evidence").unwrap(), &mut evidence).unwrap();
    assert_eq!(evidence, "archived");
    if cfg!(debug_assertions) {
        assert_eq!(fs::read(credentials.join("key")).unwrap(), b"private");
        assert!(zip.by_name("credentials/key").is_err());
    }
    let client = owner.local_client().await.unwrap();
    check_status(&client).await;
    owner.shutdown().await.unwrap();
}

async fn check_status(client: &crate::connection::host::Session) {
    let options = StatusGetOptions { context: client.call_options().unwrap() };
    let reply = client.client().status.get_with(options).await.unwrap();
    assert!(reply.status.is_some());
}

async fn credential(owner: &DesktopSession) -> Option<LocalCredential> {
    owner.local_client().await.unwrap().local_credential().cloned()
}

fn attach(endpoint: String, credential: Option<LocalCredential>) -> BackendSelection {
    BackendSelection::Attach {
        request: ConnectRequest {
            target: ConnectionTarget::Local { endpoint, credential },
            expected_backend_id: None,
        },
    }
}

fn reason(result: Result<crate::native_session::DesktopSessionSnapshot, DesktopSessionError>) -> Option<StorageResetReason> {
    match result {
        Err(DesktopSessionError::StorageReset { reason, .. }) => Some(reason),
        _ => None,
    }
}

/* === Tests === */

#[tokio::test]
async fn reset_refuses_unowned() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let store = root.path().join("store");
    let storage = StorageRoot::new(store.clone(), root.path().join("application"));
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("local.sqlite"), b"kept").unwrap();

    // Neither an attachment nor a desktop whose backend is unavailable owns it.
    let archive = root.path().join("backup.zip");
    let attached = DesktopSession::attached(ConnectionSession::default());
    let refused = attached.backup_and_reset_local_storage(storage.clone(), archive.clone()).await;
    assert_eq!(reason(refused), Some(StorageResetReason::NotOwned));
    let idle = DesktopSession::with_local_configuration(ConnectionSession::default(), Err("never started".into()));
    assert_eq!(reason(idle.backup_and_reset_local_storage(storage, archive.clone()).await), Some(StorageResetReason::NotOwned));
    assert!(store.join("local.sqlite").exists());
    assert!(!archive.exists());
}

#[test]
fn backup_archives_store() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let store = root.path().join("store");
    let storage = StorageRoot::new(store.clone(), root.path().join("application"));
    fs::create_dir_all(store.join("artifacts/cycle-1/nested")).unwrap();
    fs::create_dir_all(store.join("uploads/pending")).unwrap();
    fs::write(store.join("local.sqlite"), b"rows").unwrap();
    fs::write(store.join("local.sqlite-wal"), b"wal").unwrap();
    fs::write(store.join("local.sqlite-shm"), b"shm").unwrap();
    fs::write(store.join("artifacts/cycle-1/evidence.bin"), b"bytes").unwrap();
    fs::write(store.join("artifacts/cycle-1/nested/trace.csv"), vec![b'7'; 3 << 20]).unwrap();

    // A Backend Holding the Lease Refuses the Backup
    let lease = fs::OpenOptions::new().create(true).truncate(false).write(true).open(store.join("local.lock")).unwrap();
    lease.try_lock().unwrap();
    let destination = storage.backup_destination(time::OffsetDateTime::UNIX_EPOCH);
    assert_eq!(destination, root.path().join("store-backup-19700101T000000Z.zip"));
    assert!(matches!(
        storage.archive(&destination, |_| {}),
        Err(DesktopSessionError::StorageReset {
            reason: StorageResetReason::BackendRunning,
            ..
        })
    ));
    assert!(!destination.exists());
    drop(lease);

    // A Destination Inside the Root Is Refused
    assert!(matches!(
        storage.archive(&store.join("inside.zip"), |_| {}),
        Err(DesktopSessionError::StorageReset {
            reason: StorageResetReason::OutsideRoot,
            ..
        })
    ));

    // The Archive Holds Every Nested File, the WAL Included, but the Lease
    let mut reports = Vec::new();
    let archive = storage.archive(&destination, |bytes| reports.push(bytes)).unwrap();
    assert_eq!(archive, destination);
    let written = fs::metadata(&archive).unwrap().len();
    assert_eq!(reports.last(), Some(&written));
    assert!(reports.len() > 1, "{reports:?}");
    assert!(reports.is_sorted());
    let mut zip = zip::ZipArchive::new(fs::File::open(&archive).unwrap()).unwrap();
    let mut names = zip.file_names().map(|name| name.unwrap().into_owned()).collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            "artifacts/",
            "artifacts/cycle-1/",
            "artifacts/cycle-1/evidence.bin",
            "artifacts/cycle-1/nested/",
            "artifacts/cycle-1/nested/trace.csv",
            "local.sqlite",
            "local.sqlite-shm",
            "local.sqlite-wal",
            "uploads/",
            "uploads/pending/",
        ]
    );
    let mut evidence = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("artifacts/cycle-1/evidence.bin").unwrap(), &mut evidence).unwrap();
    assert_eq!(evidence, "bytes");
    let mut wal = String::new();
    std::io::Read::read_to_string(&mut zip.by_name("local.sqlite-wal").unwrap(), &mut wal).unwrap();
    assert_eq!(wal, "wal");
    assert_eq!(zip.by_name("artifacts/cycle-1/nested/trace.csv").unwrap().size(), 3 << 20);

    // An Existing Archive Is Never Overwritten
    assert!(storage.archive(&destination, |_| {}).is_err());
    assert_eq!(fs::metadata(&archive).unwrap().len(), written);

    // The Reset Then Empties the Root
    storage.clear().unwrap();
    assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
    assert!(archive.exists());
}

#[tokio::test]
async fn attached_backend_survives() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let backend = owner(root.path());
    let endpoint = backend.select(BackendSelection::OwnedLocal).await.unwrap().connection.endpoint.unwrap();

    let attachment = DesktopSession::attached(ConnectionSession::default());
    let mut status_updates = attachment.subscribe_status();
    assert!(matches!(attachment.select(BackendSelection::OwnedLocal).await, Err(DesktopSessionError::LocalBackendUnavailable)));
    let attached = attachment.select(attach(endpoint.clone(), credential(&backend).await)).await.unwrap();
    assert_eq!(attached.ownership, BackendOwnership::Attached);
    status_updates.changed().await.unwrap();
    let announced = status_updates.borrow_and_update().clone();
    assert_eq!(announced.ownership, BackendOwnership::Attached);
    assert!(announced.status_revision >= attached.status_revision);
    attachment.shutdown().await.unwrap();
    status_updates.changed().await.unwrap();
    let stopped = status_updates.borrow_and_update().clone();
    assert_eq!(stopped.ownership, BackendOwnership::None);
    assert!(stopped.status_revision > announced.status_revision);
    let probe = ConnectionSession::default();
    if let BackendSelection::Attach { request } = attach(endpoint, credential(&backend).await) {
        probe.connect(request).await.unwrap();
    }
    probe.disconnect().unwrap();
    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn disconnect_cancels_discovery() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let owner = DesktopSession::attached(ConnectionSession::default());
    let connecting = owner.clone();
    let task = tokio::spawn(async move { connecting.select(attach(endpoint, None)).await });
    // TCP acceptance proves an actual connection attempt is pending; no timing sleeps.
    let (_socket, _) = listener.accept().await.unwrap();
    owner.disconnect().await.unwrap();
    assert!(matches!(task.await.unwrap(), Err(DesktopSessionError::Superseded)));
    assert_eq!(owner.status().ownership, BackendOwnership::None);
}

#[tokio::test]
async fn invalid_local_attachment() {
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let backend = owner(root.path());
    let endpoint = backend.select(BackendSelection::OwnedLocal).await.unwrap().connection.endpoint.unwrap();
    let desktop = DesktopSession::with_local_configuration(ConnectionSession::default(), Err("Settings could not be read".into()));
    assert!(matches!(desktop.select(BackendSelection::OwnedLocal).await, Err(DesktopSessionError::Startup { .. })));
    assert_eq!(desktop.select(attach(endpoint, credential(&backend).await)).await.unwrap().ownership, BackendOwnership::Attached);
    desktop.shutdown().await.unwrap();
    backend.shutdown().await.unwrap();
}

/* === Tests === */

#[tokio::test]
async fn switching_cancels_work() {
    // Connect Two Independent Native Sessions to One Host
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let fixture = owner(root.path());
    let endpoint = fixture.select(BackendSelection::OwnedLocal).await.unwrap().connection.endpoint.unwrap();
    let session = ConnectionSession::default();

    let BackendSelection::Attach { request } = attach(endpoint.clone(), credential(&fixture).await) else { unreachable!() };
    let connected = session.connect(request).await.unwrap();
    let lease = session.lease(&connected.generation).unwrap();
    let pending = tokio::spawn(async move { lease.execute(std::future::pending::<Result<(), tonic::Status>>()).await });

    // Replacing the Generation Settles Pending Work Before the Next Lease
    let BackendSelection::Attach { request } = attach(endpoint, credential(&fixture).await) else { unreachable!() };
    let replacement = session.connect(request).await.unwrap();
    assert_ne!(connected.generation, replacement.generation);
    assert_eq!(pending.await.unwrap(), Err(ConnectionError::Superseded));
    assert!(matches!(session.lease(&connected.generation), Err(ConnectionError::Superseded)));
    assert_eq!(session.disconnect().unwrap().phase, ConnectionPhase::Disconnected);

    // An Attached Session Does Not Own Host Shutdown
    let client = fixture.local_client().await.unwrap();
    check_status(&client).await;
    fixture.shutdown().await.unwrap();
}

#[tokio::test]
async fn identity_is_consistent() {
    // Refuse an Explicit Identity Pin Without Publishing a Ready Connection
    let root = dokime_test_support::credentials::tempdir().unwrap();
    let fixture = owner(root.path());
    let endpoint = fixture.select(BackendSelection::OwnedLocal).await.unwrap().connection.endpoint.unwrap();
    let session = ConnectionSession::default();
    let BackendSelection::Attach { mut request } = attach(endpoint, credential(&fixture).await) else { unreachable!() };
    request.expected_backend_id = Some("another-host".into());
    assert_eq!(session.connect(request).await.unwrap_err(), ConnectionError::IdentityChanged);
    assert_eq!(session.status().phase, ConnectionPhase::Failed);
    assert!(session.status().backend.is_none());
    fixture.shutdown().await.unwrap();
}

#[tokio::test]
async fn disconnect_cancels_pending_readiness() {
    // TCP Acceptance Proves Negotiation Entered the Transport
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let session = ConnectionSession::default();
    let BackendSelection::Attach { request } = attach(format!("http://{}", listener.local_addr().unwrap()), None) else { unreachable!() };
    let connecting = session.clone();
    let pending = tokio::spawn(async move { connecting.connect(request).await });
    let (_socket, _) = listener.accept().await.unwrap();
    assert_eq!(session.status().phase, ConnectionPhase::Connecting);
    session.disconnect().unwrap();
    assert_eq!(pending.await.unwrap().unwrap_err(), ConnectionError::Superseded);
}
