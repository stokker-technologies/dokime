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

// Third Party Imports

// Local Imports
use crate::support::server::{Published, attach};
use dokime_gui::connection::ConnectionSession;
use dokime_gui::native_session::{BackendOwnership, BackendSelection, DesktopSession, DesktopSessionError};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

#[test]
fn attached_backend_survives() {
    dokime_gui::test_support::run(async {
        let root = dokime_gui::test_support::tempdir().unwrap();
        let backend = Published::start(root.path()).await;
        let endpoint = backend.endpoint();
        let attachment = DesktopSession::attached(ConnectionSession::default());
        let mut status_updates = attachment.subscribe_status();
        assert!(matches!(attachment.select(BackendSelection::OwnedLocal).await, Err(DesktopSessionError::LocalBackendUnavailable)));
        let attached = attachment.select(attach(endpoint.clone(), backend.credential())).await.unwrap();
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
        if let BackendSelection::Attach { request } = attach(endpoint, backend.credential()) {
            probe.connect(request).await.unwrap();
        }
        probe.disconnect().unwrap();
        backend.shutdown().await;
    })
}

#[test]
fn disconnect_cancels_discovery() {
    dokime_gui::test_support::run(async {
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
    })
}

#[test]
fn invalid_local_attachment() {
    dokime_gui::test_support::run(async {
        let root = dokime_gui::test_support::tempdir().unwrap();
        let backend = Published::start(root.path()).await;
        let desktop = DesktopSession::with_local_configuration(ConnectionSession::default(), Err("Settings could not be read".into()));
        assert!(matches!(desktop.select(BackendSelection::OwnedLocal).await, Err(DesktopSessionError::Startup { .. })));
        assert_eq!(desktop.select(attach(backend.endpoint(), backend.credential())).await.unwrap().ownership, BackendOwnership::Attached);
        desktop.shutdown().await.unwrap();
        backend.shutdown().await;
    })
}

/* === Tests === */
