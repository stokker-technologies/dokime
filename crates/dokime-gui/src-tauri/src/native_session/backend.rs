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

use super::{BackendDiagnostics, DesktopSessionError};
use crate::connection::host::{self, Connection};
use std::path::PathBuf;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, Debug)]
pub struct Backend {
    pub root: PathBuf,
    pub log: Option<PathBuf>,
    #[cfg(any(test, feature = "testing"))]
    credentials: dokime_runtime::CredentialNamespace,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Backend {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            log: None,
            // Capture the story namespace before startup moves to a separate task.
            #[cfg(any(test, feature = "testing"))]
            credentials: crate::test_support::credentials(),
        }
    }

    pub fn with_log(mut self, log: Option<PathBuf>) -> Self {
        self.log = log;
        self
    }
}

/* === Public Functions === */

pub async fn start(backend: &Backend, mut on_phase: impl FnMut(&str) + Send) -> Result<(Connection, String), DesktopSessionError> {
    on_phase("starting");
    let settings = host::desktop_settings();
    #[cfg(any(test, feature = "testing"))]
    let settings = {
        let mut settings = settings;
        settings.host.credentials = backend.credentials.clone();
        settings
    };
    let mut connection = Connection::new(settings).map_err(|error| failure(backend, error))?;
    let session = connection.start(&backend.root).await.map_err(|error| failure(backend, error))?;
    tracing::info!(endpoint = session.endpoint(), root = %backend.root.display(), "Execution Host Ready");
    Ok((connection, session.endpoint().to_owned()))
}

/* === Private Functions === */

fn failure(backend: &Backend, error: host::Error) -> DesktopSessionError {
    if let host::Error::Host(dokime_runtime::Error::OccupiedRoot(root)) = error {
        let message = format!(
            "The data folder {} is in use by another host. Connect to that host, close its owner or select a fresh storage root.",
            root.display()
        );
        return DesktopSessionError::BackendRunning { root, message };
    }
    let message = format!("Start Local Host at {}: {error}", backend.root.display());
    DesktopSessionError::Startup {
        message: message.clone(),
        diagnostics: Some(Box::new(BackendDiagnostics {
            cause: message,
            log: backend.log.as_ref().map(|path| path.display().to_string()),
        })),
    }
}

/* === Tests === */
