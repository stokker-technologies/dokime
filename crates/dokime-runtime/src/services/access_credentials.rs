/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Product Credential Persistence for Library Access

/* === Imports === */

// Standard Library Imports
use std::{fmt::Display, io, sync::Mutex};

// Third Party Imports
use dokime_operations::host::credentials::Vault;
use harmos_protocol::host::access::ListenerValue;
use harmos_runtime::grpc::access::{CredentialStore, Credentials, Pairing, Pending};
use serde::{Deserialize, Serialize};

// Local Imports

/* === Constants === */

/// The `settings.toml` Table Holding the Listener, Certificate and Pairings.
pub(crate) const KEY: &str = "access";

/* === Structs === */

/// Access State in `settings.toml`; Each Revision's Private Key Is the Vault Entry `access:<revision>`.
pub(super) struct Store {
    settings: dokime_storage::settings::Settings,
    vault: Vault,
    commit: Mutex<()>,
    // Organization Policy Can Keep the Listener Off Whatever Was Saved Before It Applied.
    remote_access: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Snapshot {
    pub revision: u64,
    pub listener_revision: u64,
    #[serde(with = "dokime_storage::settings::message::option")]
    pub listener: Option<ListenerValue>,
    pub certificate_pem: String,
    pub pairings: Vec<SavedPairing>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedPairing {
    pub id: String,
    pub label: String,
    pub credential_sha256: Vec<u8>,
}

/* === Implementations === */

impl Store {
    pub(super) fn new(settings: dokime_storage::settings::Settings, vault: Vault, remote_access: bool) -> Self {
        Self {
            settings,
            vault,
            commit: Mutex::new(()),
            remote_access,
        }
    }

    /// Removes the Saved Key, Any Unpublished Next Key and Any Retired Previous Key, Then the Access State.
    pub(super) fn remove(&self) -> crate::Result<()> {
        let _guard = self.commit.lock().map_err(|_| crate::Error::Invalid("Remove Access Credentials: Store Lock Failed".into()))?;
        if let Some(value) = self.settings.get::<Snapshot>(KEY)? {
            for revision in value.revision.saturating_sub(1)..=value.revision.saturating_add(1) {
                self.vault
                    .delete(&key(revision))
                    .map_err(|error| crate::Error::Invalid(format!("Remove Root Access Credential: {error}")))?;
            }
        }
        self.settings.delete(KEY)?;
        Ok(())
    }
}

impl CredentialStore for Store {
    fn load(&self) -> Pending<'_, Option<Credentials>> {
        Box::pin(logged("Load Access Credentials", async move {
            let _guard = self.commit.lock().map_err(|_| io::Error::other("Load Access Credentials: Store Lock Failed"))?;
            let Some(value) = self.settings.get::<Snapshot>(KEY)? else { return Ok(None) };
            let private_key = self.vault.get(&key(value.revision))?;
            let mut listener = value.listener.ok_or_else(|| io::Error::other("Load Access Credentials: Missing Listener"))?;
            listener.enabled &= self.remote_access;
            Ok(Some(Credentials {
                revision: value.revision,
                listener_revision: value.listener_revision,
                listener,
                certificate_pem: value.certificate_pem,
                private_key_pem: private_key.to_string(),
                pairings: value
                    .pairings
                    .into_iter()
                    .map(|p| Pairing {
                        id: p.id,
                        label: p.label,
                        credential_sha256: p.credential_sha256,
                    })
                    .collect(),
            }))
        }))
    }
    fn commit(&self, expected_revision: u64, value: Credentials) -> Pending<'_, ()> {
        Box::pin(logged("Commit Access Credentials", async move {
            let _guard = self.commit.lock().map_err(|_| io::Error::other("Commit Access Credentials: Store Lock Failed"))?;
            let previous = self.settings.get::<Snapshot>(KEY)?;
            if previous.as_ref().map_or(0, |value| value.revision) != expected_revision || value.revision <= expected_revision {
                return Err(io::Error::other("Commit Access Credentials: Get Again and Retry the Revision").into());
            }
            // The Next Key Is Written Under Its Own Revision, So the Published State Always Names a Key That Exists.
            self.vault.set(&key(value.revision), &value.private_key_pem)?;
            let snapshot = Snapshot {
                revision: value.revision,
                listener_revision: value.listener_revision,
                listener: Some(value.listener),
                certificate_pem: value.certificate_pem,
                pairings: value
                    .pairings
                    .into_iter()
                    .map(|p| SavedPairing {
                        id: p.id,
                        label: p.label,
                        credential_sha256: p.credential_sha256,
                    })
                    .collect(),
            };
            match self.settings.compare(KEY, previous.as_ref(), &snapshot) {
                Ok(true) => {}
                outcome => {
                    if let Err(error) = self.vault.delete(&key(value.revision)) {
                        tracing::warn!(%error, "Remove Unpublished Access Key");
                    }
                    return match outcome {
                        Err(error) => Err(error.into()),
                        _ => Err(io::Error::other("Commit Access Credentials: Get Again and Retry the Revision").into()),
                    };
                }
            }
            if let Some(previous) = previous
                && let Err(error) = self.vault.delete(&key(previous.revision))
            {
                tracing::warn!(%error, "Remove Retired Access Key");
            }
            Ok(())
        }))
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// The Vault Entry Holding One Access Revision's Private Key.
fn key(revision: u64) -> String {
    format!("access:{revision}")
}

/// The Library Reports Only That the Credential Store Was Unavailable; the Host Log Keeps the Cause.
async fn logged<T, E: Display>(action: &'static str, work: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    let result = work.await;
    if let Err(error) = &result {
        tracing::error!(%error, "{action}");
    }
    result
}

/* === Tests === */
