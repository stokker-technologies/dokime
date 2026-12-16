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
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

// Third Party Imports
use tokio::sync::{
    self,
    watch::{self, Receiver, Sender},
};
use tokio_util::sync::CancellationToken;

// Local Imports

use super::backend::Backend;
use super::storage::StorageRoot;
use super::{BackendOwnership, BackendSelection, DesktopSessionError, DesktopSessionSnapshot, StorageResetReason};
use crate::connection::{
    ConnectRequest, ConnectionSession, ConnectionTarget,
    host::{Connection, Session},
};
use dokime_client_internal::SettingsGetOptions;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone)]
pub struct DesktopSession(Arc<Inner>);

struct Inner {
    connection: ConnectionSession,
    state: Mutex<State>,
    status_updates: Sender<DesktopSessionSnapshot>,
    transition: sync::Mutex<Resources>,
    local: Option<Result<Backend, String>>,
    // Cancelled once, when the operator exits without finishing.
    abandon: CancellationToken,
}

struct State {
    revision: u64,
    status_revision: u64,
    closing: bool,
    ownership: BackendOwnership,
    phase: Option<String>,
    archived: Option<u64>,
    archive: Option<String>,
    // The log the last failed owned start reported; the only file the shell
    // opens on the WebView's behalf.
    startup_log: Option<PathBuf>,
}

#[derive(Default)]
struct Resources {
    local: Option<Connection>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl DesktopSession {
    pub fn attached(connection: ConnectionSession) -> Self {
        let initial = DesktopSessionSnapshot {
            status_revision: 0,
            ownership: BackendOwnership::None,
            phase: None,
            archived_bytes: None,
            archive: None,
            connection: connection.status(),
        };
        let (status_updates, _) = watch::channel(initial);
        Self(Arc::new(Inner {
            connection,
            state: Mutex::new(State {
                revision: 0,
                status_revision: 0,
                closing: false,
                ownership: BackendOwnership::None,
                phase: None,
                archived: None,
                archive: None,
                startup_log: None,
            }),
            status_updates,
            transition: sync::Mutex::new(Resources::default()),
            local: None,
            abandon: CancellationToken::new(),
        }))
    }
    pub fn with_local_backend(connection: ConnectionSession, backend: Backend) -> Self {
        Self::with_local_configuration(connection, Ok(backend))
    }
    pub fn with_local_configuration(connection: ConnectionSession, backend: Result<Backend, String>) -> Self {
        let mut owner = Self::attached(connection);
        Arc::get_mut(&mut owner.0).expect("new owner").local = Some(backend);
        #[cfg(any(test, feature = "testing"))]
        crate::test_support::register(owner.clone());
        owner
    }
    pub fn status(&self) -> DesktopSessionSnapshot {
        let state = self.0.state.lock().expect("desktop owner poisoned");
        self.snapshot(&state)
    }
    pub fn subscribe_status(&self) -> Receiver<DesktopSessionSnapshot> {
        self.0.status_updates.subscribe()
    }
    fn snapshot(&self, state: &State) -> DesktopSessionSnapshot {
        DesktopSessionSnapshot {
            status_revision: state.status_revision,
            ownership: state.ownership.clone(),
            phase: state.phase.clone(),
            archived_bytes: state.archived,
            archive: state.archive.clone(),
            connection: self.0.connection.status(),
        }
    }
    fn publish_status(&self, state: &mut State) -> DesktopSessionSnapshot {
        state.status_revision = state.status_revision.saturating_add(1);
        let snapshot = self.snapshot(state);
        self.0.status_updates.send_replace(snapshot.clone());
        snapshot
    }
    fn report_phase(&self, revision: u64, phase: &str) {
        let mut state = self.0.state.lock().expect("desktop owner poisoned");
        if state.revision == revision {
            state.phase = Some(phase.to_owned());
            state.archived = None;
            self.publish_status(&mut state);
        }
    }
    pub fn startup_log(&self) -> Option<PathBuf> {
        let state = self.0.state.lock().expect("desktop owner poisoned");
        state.startup_log.clone()
    }
    fn fail(&self, revision: u64, error: &DesktopSessionError) {
        let error = match error {
            DesktopSessionError::Archived { error, .. } => error.as_ref(),
            error => error,
        };
        let log = match error {
            DesktopSessionError::Startup { diagnostics: Some(diagnostics), .. } => diagnostics.log.as_deref().map(PathBuf::from),
            _ => None,
        };
        let mut state = self.0.state.lock().expect("desktop owner poisoned");
        if state.revision == revision {
            state.phase = None;
            state.archived = None;
            state.startup_log = log;
            self.publish_status(&mut state);
        }
    }
    pub async fn select(&self, selection: BackendSelection) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        let selected = if let BackendSelection::Profile { identifier } = &selection {
            let document = super::super::connection::registry::load().await.map_err(|error| DesktopSessionError::Connection { error })?;
            Some(
                crate::connection::registry::get(&document, identifier)
                    .map_err(|error| DesktopSessionError::Startup {
                        message: error.to_string(),
                        diagnostics: None,
                    })?
                    .clone(),
            )
        } else {
            None
        };
        let selection = if let Some(profile) = &selected {
            BackendSelection::Attach {
                request: ConnectRequest {
                    target: ConnectionTarget::Remote {
                        pairing_file: profile.pairing_file.clone(),
                    },
                    expected_backend_id: None,
                },
            }
        } else {
            selection
        };
        if let BackendSelection::Attach { request } = &selection {
            ConnectionSession::validate_target(request.target.clone()).map_err(|error| DesktopSessionError::Connection { error })?;
        }
        if matches!(selection, BackendSelection::OwnedLocal) {
            self.backend()?;
        }
        let revision = self.begin(false)?;
        let owner = self.clone();
        let result = tokio::spawn(async move { owner.select_owned(revision, selection).await }).await.map_err(|error| {
            DesktopSessionError::Startup {
                message: error.to_string(),
                diagnostics: None,
            }
        })?;
        // Startup is over, one way or another: whatever phase it last
        // reported no longer describes anything a caller should show. The
        // success path already clears it before publishing its snapshot;
        // this covers every way `select_owned` can fail instead, and keeps
        // the failed start's log for the shell to open.
        if let Err(error) = &result {
            self.fail(revision, error);
        }
        if let (Ok(snapshot), Some(profile)) = (&result, selected)
            && let Err(error) = self.0.connection.selected_profile(&snapshot.connection.generation, profile.identifier)
        {
            if self.current(revision).is_ok() {
                self.0.connection.disconnect().map_err(|error| DesktopSessionError::Connection { error })?;
                let failure = DesktopSessionError::Connection { error };
                self.fail(revision, &failure);
                return Err(failure);
            }
            return Err(DesktopSessionError::Superseded);
        }
        result
    }
    pub fn remove_profile(&self, identifier: &str) -> Result<(), DesktopSessionError> {
        let mut state = self.0.state.lock().expect("desktop owner poisoned");
        if self.0.connection.disconnect_profile(identifier).map_err(|error| DesktopSessionError::Connection { error })? {
            state.revision = state.revision.checked_add(1).ok_or(DesktopSessionError::Superseded)?;
            state.ownership = BackendOwnership::None;
            state.phase = None;
            self.publish_status(&mut state);
        }
        Ok(())
    }
    pub async fn local_client(&self) -> Result<Session, DesktopSessionError> {
        let mut resources = self.0.transition.lock().await;
        if resources.local.is_none() {
            let backend = self.backend()?;
            let (local, _) = super::backend::start(&backend, |_| {}).await?;
            resources.local = Some(local);
        }
        resources.local.as_ref().expect("local host initialized").session().map_err(|error| DesktopSessionError::Startup {
            message: error.to_string(),
            diagnostics: None,
        })
    }

    /// Stop the Owned Backend, Archive Its Storage Root, Empty It and Start It Again.
    pub async fn backup_and_reset_local_storage(
        &self, root: StorageRoot, destination: PathBuf,
    ) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        // Only a Desktop That Owns a Local Backend Owns Its Storage Root.
        self.backend().map_err(|error| DesktopSessionError::StorageReset {
            reason: StorageResetReason::NotOwned,
            message: format!("This desktop does not own a local backend: {error}"),
        })?;
        let revision = self.begin(false)?;
        let owner = self.clone();
        let result = tokio::spawn(async move { owner.recover(revision, root, destination).await })
            .await
            .map_err(|error| reset_failure(error.to_string()))?;
        if let Err(error) = &result {
            self.fail(revision, error);
        }
        result
    }
    pub async fn disconnect(&self) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        self.stop(false).await
    }
    pub async fn shutdown(&self) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        self.stop(true).await
    }
    // End the owned backend now, without the rest of its orderly stop.
    pub fn abandon(&self) {
        self.0.abandon.cancel();
    }
    fn backend(&self) -> Result<Backend, DesktopSessionError> {
        self.0
            .local
            .clone()
            .ok_or(DesktopSessionError::LocalBackendUnavailable)?
            .map_err(|message| DesktopSessionError::Startup { message, diagnostics: None })
    }
    fn begin(&self, closing: bool) -> Result<u64, DesktopSessionError> {
        let mut state = self.0.state.lock().expect("desktop owner poisoned");
        if state.closing && !closing {
            return Err(DesktopSessionError::ShuttingDown);
        }
        state.revision = state.revision.checked_add(1).ok_or(DesktopSessionError::ShuttingDown)?;
        state.closing |= closing;
        state.phase = None;
        state.archived = None;
        state.archive = None;
        state.startup_log = None;
        // A Hidden Closing Window Releases Its Client Watches Before the Host Drains.
        state.ownership = BackendOwnership::None;
        self.0.connection.disconnect().map_err(|error| DesktopSessionError::Connection { error })?;
        self.publish_status(&mut state);
        Ok(state.revision)
    }
    fn current(&self, revision: u64) -> Result<(), DesktopSessionError> {
        if self.0.state.lock().expect("desktop owner poisoned").revision == revision {
            Ok(())
        } else {
            Err(DesktopSessionError::Superseded)
        }
    }
    async fn stop(&self, closing: bool) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        let started = Instant::now();
        let revision = self.begin(closing)?;
        tracing::debug!(stage = "disconnect", elapsed_ms = started.elapsed().as_millis(), "desktop shutdown stage completed");
        let owner = self.clone();
        tokio::spawn(async move {
            let started = Instant::now();
            let mut resources = owner.0.transition.lock().await;
            tracing::debug!(stage = "session_transition", elapsed_ms = started.elapsed().as_millis(), "desktop shutdown stage completed");
            if closing {
                let started = Instant::now();
                let result = resources.shutdown(&owner.0.abandon).await;
                tracing::debug!(stage = "embedded_host", elapsed_ms = started.elapsed().as_millis(), "desktop shutdown stage completed");
                result?;
            }
            owner.current(revision)?;
            let started = Instant::now();
            owner.0.connection.join_retired().await;
            tracing::debug!(stage = "retired_connections", elapsed_ms = started.elapsed().as_millis(), "desktop shutdown stage completed");
            Ok(owner.status())
        })
        .await
        .map_err(|error| DesktopSessionError::Shutdown { message: error.to_string() })?
    }
    async fn recover(
        &self, revision: u64, root: StorageRoot, destination: PathBuf,
    ) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        let mut resources = self.0.transition.lock().await;
        self.current(revision)?;

        // Stop the Owned Host So Nothing Holds the Root
        self.report_phase(revision, "stopping");
        resources.shutdown(&self.0.abandon).await?;
        self.current(revision)?;

        // Archive, Then Empty the Root Off the Async Workers
        let owner = self.clone();
        let archive = tokio::task::spawn_blocking(move || {
            owner.report_phase(revision, "archiving");
            let archive = root.archive(&destination, |bytes| owner.report_archived(revision, bytes))?;
            owner.current(revision)?;
            owner.report_phase(revision, "deleting");
            root.clear()?;
            Ok::<_, DesktopSessionError>(archive)
        })
        .await
        .map_err(|error| reset_failure(error.to_string()))??;
        let archive = archive.display().to_string();
        {
            let mut state = self.0.state.lock().expect("desktop owner poisoned");
            if state.revision == revision {
                state.archive = Some(archive.clone());
                self.publish_status(&mut state);
            }
        }

        // Start on the Empty Root; a Failure Still Names the Saved Archive
        self.establish(revision, BackendSelection::OwnedLocal, &mut resources).await.map_err(|error| DesktopSessionError::Archived {
            archive,
            error: Box::new(error),
        })
    }
    fn report_archived(&self, revision: u64, bytes: u64) {
        let mut state = self.0.state.lock().expect("desktop owner poisoned");
        if state.revision == revision {
            state.archived = Some(bytes);
            self.publish_status(&mut state);
        }
    }
    async fn select_owned(&self, revision: u64, selection: BackendSelection) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        let mut resources = self.0.transition.lock().await;
        self.current(revision)?;
        self.establish(revision, selection, &mut resources).await
    }
    async fn establish(
        &self, revision: u64, selection: BackendSelection, resources: &mut Resources,
    ) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
        let (request, ownership) = match selection {
            BackendSelection::Profile { .. } => unreachable!("profile resolved before transition"),
            BackendSelection::Attach { request } => (request, BackendOwnership::Attached),
            BackendSelection::OwnedLocal => {
                if resources.local.is_none() {
                    let backend = self.backend()?;
                    let (process, _) = super::backend::start(&backend, move |phase| self.report_phase(revision, phase)).await?;
                    resources.local = Some(process);
                }
                let endpoint = resources
                    .local
                    .as_ref()
                    .expect("local owner initialized")
                    .session()
                    .map_err(|error| DesktopSessionError::Startup {
                        message: error.to_string(),
                        diagnostics: None,
                    })?
                    .endpoint()
                    .to_owned();
                (
                    ConnectRequest {
                        target: ConnectionTarget::Local { endpoint },
                        expected_backend_id: None,
                    },
                    BackendOwnership::OwnedLocal,
                )
            }
        };
        if let Err(error) = self.current(revision) {
            resources.shutdown(&self.0.abandon).await?;
            return Err(error);
        }
        if matches!(&self.0.local, Some(Ok(_))) {
            let preferences = async {
                if resources.local.is_none() {
                    let backend = self.backend()?;
                    let (local, _) = super::backend::start(&backend, |_| {}).await?;
                    resources.local = Some(local);
                }
                let session =
                    resources.local.as_ref().expect("local host initialized").session().map_err(|error| DesktopSessionError::Startup {
                        message: error.to_string(),
                        diagnostics: None,
                    })?;
                let context = session.call_options().map_err(|error| DesktopSessionError::Startup {
                    message: error.to_string(),
                    diagnostics: None,
                })?;
                let options = SettingsGetOptions { context, ..Default::default() };
                let snapshot = session.execute("Settings.Get", session.client().settings.get_with(options)).await.map_err(|error| {
                    DesktopSessionError::Startup {
                        message: error.to_string(),
                        diagnostics: None,
                    }
                })?;
                snapshot.value.and_then(|settings| settings.client).ok_or_else(|| DesktopSessionError::Startup {
                    message: "Read Local Preferences: Host Omitted Client Settings".into(),
                    diagnostics: None,
                })
            }
            .await;
            match preferences {
                Ok(preferences) => self.0.connection.set_preferences(preferences),
                Err(_) if matches!(&ownership, BackendOwnership::Attached) => {
                    // The request boundary records failures; this event records the fallback.
                    tracing::info!("Using Current Client Limits While Local Preferences Are Unavailable");
                }
                Err(error) => return Err(error),
            }
        }
        let connected = self.0.connection.connect(request).await;
        if let Err(error) = self.current(revision) {
            self.0.connection.disconnect().map_err(|error| DesktopSessionError::Connection { error })?;
            resources.shutdown(&self.0.abandon).await?;
            return Err(error);
        }
        match connected {
            Ok(connection) => {
                let client =
                    self.0.connection.lease(&connection.generation).map_err(|error| DesktopSessionError::Connection { error })?.client();
                let local =
                    resources.local.as_ref().map(|local| local.session()).transpose().map_err(|error| DesktopSessionError::Startup {
                        message: error.to_string(),
                        diagnostics: None,
                    })?;
                // The owned host keeps its observer across selection changes. An attached
                // view of that same host shares its product epoch and needs no second watch.
                if local.as_ref().is_none_or(|local| local.product_epoch() != client.product_epoch()) {
                    let _ = client.observe_plugins().await;
                }
                let snapshot = {
                    let mut state = self.0.state.lock().expect("desktop owner poisoned");
                    if state.revision == revision {
                        state.ownership = ownership.clone();
                        // Startup is over: whatever phase it last reported no
                        // longer describes anything a caller should show.
                        state.phase = None;
                        state.archived = None;
                        Some(self.publish_status(&mut state))
                    } else {
                        None
                    }
                };
                if let Some(snapshot) = snapshot {
                    return Ok(snapshot);
                }
                self.0.connection.disconnect().map_err(|error| DesktopSessionError::Connection { error })?;
                resources.shutdown(&self.0.abandon).await?;
                Err(DesktopSessionError::Superseded)
            }
            Err(error) => {
                resources.shutdown(&self.0.abandon).await?;
                Err(DesktopSessionError::Connection { error })
            }
        }
    }
}

impl Resources {
    async fn shutdown(&mut self, abandon: &CancellationToken) -> Result<(), DesktopSessionError> {
        if let Some(mut local) = self.local.take() {
            tokio::select! {
                result = local.close() => result.map_err(|error| DesktopSessionError::Shutdown { message: error.to_string() })?,
                () = abandon.cancelled() => {
                    tracing::warn!("exiting without finishing the embedded server drain");
                    return Err(DesktopSessionError::Shutdown { message: "The local server drain was interrupted.".to_owned() });
                }
            }
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn reset_failure(message: String) -> DesktopSessionError {
    DesktopSessionError::StorageReset {
        reason: StorageResetReason::Failed,
        message,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_disconnects_before_the_host_transition_and_refuses_new_selection() {
        let connection = ConnectionSession::default();
        let generation = connection.status().generation;
        let owner = DesktopSession::attached(connection.clone());
        owner.0.state.lock().unwrap().ownership = BackendOwnership::Attached;
        owner.begin(true).unwrap();
        assert_eq!(owner.status().ownership, BackendOwnership::None);
        assert_ne!(connection.status().generation, generation);
        assert!(matches!(owner.begin(false), Err(DesktopSessionError::ShuttingDown)));
    }

    #[tokio::test]
    async fn status_watch_publishes_lifecycle_changes_and_ignores_stale_callbacks() {
        let owner = DesktopSession::attached(ConnectionSession::default());
        let mut updates = owner.subscribe_status();
        assert_eq!(updates.borrow_and_update().status_revision, 0);

        let revision = owner.begin(false).unwrap();
        let started = next_status(&mut updates).await;
        assert_eq!(started.status_revision, 1);

        owner.report_phase(revision, "storage");
        let phase = next_status(&mut updates).await;
        assert_eq!(phase.phase.as_deref(), Some("storage"));
        assert_eq!(phase.status_revision, 2);

        owner.fail(
            revision,
            &DesktopSessionError::Startup {
                message: "failed".to_owned(),
                diagnostics: None,
            },
        );
        let failed = next_status(&mut updates).await;
        assert_eq!(failed.phase, None);
        assert_eq!(failed.archived_bytes, None);
        assert_eq!(failed.status_revision, 3);

        let next_revision = owner.begin(false).unwrap();
        let restarted = next_status(&mut updates).await;
        assert!(restarted.status_revision > failed.status_revision);
        owner.report_phase(revision, "stale");
        assert!(!updates.has_changed().unwrap());

        owner.report_phase(next_revision, "plugins");
        let latest = next_status(&mut updates).await;
        assert_eq!(latest.phase.as_deref(), Some("plugins"));
        assert!(latest.status_revision > restarted.status_revision);
    }

    async fn next_status(updates: &mut Receiver<DesktopSessionSnapshot>) -> DesktopSessionSnapshot {
        updates.changed().await.unwrap();
        updates.borrow_and_update().clone()
    }
}
