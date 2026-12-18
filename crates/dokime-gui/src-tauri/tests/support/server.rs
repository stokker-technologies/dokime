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
use std::path::Path;

// Local Imports

use dokime_client_internal::PluginsCreateOptions;
use dokime_client_internal::{PluginsGetOptions, PluginsWatchOptions};
use harmos_protocol::host::PluginPlacement;
use harmos_protocol::host::PluginRemote;
use harmos_protocol::host::PluginState;
use harmos_protocol::host::PluginValue;
use harmos_protocol::host::plugin_placement;

use dokime_gui::connection::{ConnectRequest, ConnectionSession, ConnectionTarget};
use dokime_gui::native_session::{BackendSelection, DesktopSession, backend::Backend};
use dokime_runtime::services::LocalCredential;
use dokime_sdk::Import;
use dokime_sdk::Origin;
use dokime_sdk::origin;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Fixture {
    pub session: ConnectionSession,
    pub owner: DesktopSession,
    _root: dokime_gui::test_support::Root,
}

pub struct Published {
    owner: DesktopSession,
    endpoint: String,
    credential: Option<LocalCredential>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Fixture {
    pub async fn new() -> Self {
        // Seed an Imported Evidence Container Through the Current Storage Owner
        let root = dokime_gui::test_support::tempdir().unwrap();
        let storage = dokime_storage::Store::open(root.path()).unwrap();
        storage
            .create(&dokime_storage::Execution {
                identifier: "desktop-content".into(),
                cycle: "desktop-cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                ..Default::default()
            })
            .unwrap();
        drop(storage);

        // Start the Same Embedded Host and SDK Connection as the Running Desktop
        let session = ConnectionSession::default();
        let owner = DesktopSession::with_local_backend(session.clone(), Backend::new(root.path().to_owned()));
        owner.select(BackendSelection::OwnedLocal).await.unwrap();
        Self { session, owner, _root: root }
    }

    pub fn generation(&self) -> u64 {
        self.session.status().generation.parse().unwrap()
    }

    pub async fn client(&self) -> dokime_gui::connection::host::Session {
        self.owner.local_client().await.unwrap()
    }

    pub async fn credential(&self) -> Option<LocalCredential> {
        credential(&self.owner).await
    }

    pub async fn thermal(&self) -> dokime_runtime::PluginProcess {
        // Use the Shared SDK Fixture Produced Before This Story
        let executable = std::env::var_os("DOKIME_THERMAL_PLUGIN")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| dokime_gui::test_support::fixture("dokime-rust-thermal"));
        let placement = dokime_runtime::PlacementSettings {
            reconnect_delay: std::time::Duration::from_millis(25),
            stream_window: std::num::NonZeroUsize::new(8).unwrap(),
            interval_window: dokime_runtime::INTERVAL_WINDOW,
            interval_lag: dokime_runtime::INTERVAL_LAG,
            message_bytes: std::num::NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
            plugin_load: dokime_runtime::PLUGIN_LOAD,
        };
        let plugin = dokime_runtime::PluginProcess::start(&executable, true, &placement).await.unwrap();
        let session = self.client().await;
        let options = PluginsCreateOptions {
            context: session.call_options().unwrap(),
            ..Default::default()
        };
        let placement = PluginPlacement {
            kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: plugin.endpoint().into() })),
        };
        let admitted = session
            .execute(
                "Plugins.Create",
                session.client().plugins.create_with("desktop_thermal", placement, PluginValue { enabled: true }, options),
            )
            .await
            .unwrap();
        let mut entry = admitted;
        let options = PluginsWatchOptions {
            name: Some(entry.name.clone()),
            context: session.call_options().unwrap(),
            ..Default::default()
        };
        let mut watching = session.execute("Plugins.Watch", session.client().plugins.watch_with(options)).await.unwrap();
        while entry.state != PluginState::Ready as i32 {
            assert!(entry.failure.is_none(), "Admit Desktop Fixture: {:?}", entry.failure);
            assert_ne!(entry.state, PluginState::Stopped as i32);
            session.execute("Plugins.Watch", watching.next()).await.unwrap().expect("Admit Desktop Fixture: Watch Closed");
            let options = PluginsGetOptions {
                context: session.call_options().unwrap(),
                ..Default::default()
            };
            entry = session.execute("Plugins.Get", session.client().plugins.get_with(entry.name, options)).await.unwrap().entry.unwrap();
        }
        drop(watching);
        plugin
    }

    pub async fn close(self) {
        self.owner.shutdown().await.unwrap();
    }
}

impl Published {
    pub async fn start(root: &Path) -> Self {
        let owner = DesktopSession::with_local_backend(ConnectionSession::default(), Backend::new(root.to_owned()));
        let endpoint = owner.select(BackendSelection::OwnedLocal).await.unwrap().connection.endpoint.unwrap();
        let credential = credential(&owner).await;
        Self { owner, endpoint, credential }
    }

    pub fn endpoint(&self) -> String {
        self.endpoint.clone()
    }

    pub fn credential(&self) -> Option<LocalCredential> {
        self.credential.clone()
    }

    pub async fn shutdown(self) {
        self.owner.shutdown().await.unwrap();
    }
}

/* === Public Functions === */

/// The Bearer an Attachment Needs to Reach a Desktop-Owned Host.
pub async fn credential(owner: &DesktopSession) -> Option<LocalCredential> {
    owner.local_client().await.unwrap().local_credential().cloned()
}

pub fn attach(endpoint: String, credential: Option<LocalCredential>) -> BackendSelection {
    BackendSelection::Attach {
        request: ConnectRequest {
            target: ConnectionTarget::Local { endpoint, credential },
            expected_backend_id: None,
        },
    }
}

/* === Private Functions === */

/* === Tests === */
