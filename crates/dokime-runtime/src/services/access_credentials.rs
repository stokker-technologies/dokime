/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Product Credential Persistence for Library Access

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{fmt::Display, io, sync::Mutex};

// Third Party Imports
use dokime_operations::host::credentials::{CredentialNamespace, Entry};
use harmos_runtime::grpc::access::{CredentialStore, Credentials, Pairing, Pending};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

// Local Imports

use harmos_protocol::host::access::ListenerValue;

/* === Constants === */

/// The Credential Owner Name of Access Keys Inside the Host's Namespace.
const OWNER: &str = "access";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(super) struct Store {
    settings: dokime_storage::settings::Settings,
    host_id: String,
    service: String,
    commit: Mutex<()>,
}

/// The Access Listener, Its Certificate and Pairings, Saved in `settings.toml`; Keys Stay in the Credential Store.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Snapshot {
    revision: u64,
    listener_revision: u64,
    #[serde(with = "dokime_storage::settings::message::option")]
    listener: Option<ListenerValue>,
    certificate_pem: String,
    key_slot: String,
    pairings: Vec<SavedPairing>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct SavedPairing {
    id: String,
    label: String,
    credential_sha256: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct KeySlots {
    slots: Vec<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub(super) fn new(settings: dokime_storage::settings::Settings, host_id: String, namespace: &CredentialNamespace) -> Self {
        Self {
            settings,
            host_id,
            service: namespace.service(OWNER),
            commit: Mutex::new(()),
        }
    }
    fn key(&self, slot: &str) -> Result<Entry, keyring::Error> {
        Entry::new(&self.service, &format!("{}:{slot}", self.host_id))
    }

    pub(super) fn remove(&self) -> crate::Result<()> {
        let _guard = self.commit.lock().map_err(|_| crate::Error::Invalid("Remove Access Credentials: Store Lock Failed".into()))?;
        self.remove_keys(None)?;
        self.settings.delete("access")?;
        Ok(())
    }

    fn remove_keys(&self, retained: Option<&str>) -> crate::Result<()> {
        let mut slots = self.settings.get::<KeySlots>("access-key-slots")?.unwrap_or_default();
        if let Some(value) = self.settings.get::<Snapshot>("access")?
            && !slots.slots.contains(&value.key_slot)
        {
            slots.slots.push(value.key_slot);
        }
        for slot in &slots.slots {
            if retained == Some(slot.as_str()) {
                continue;
            }
            match self.key(slot).and_then(|key| key.delete_credential()) {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(error) => return Err(crate::Error::Invalid(format!("Remove Root Access Credential: {error}"))),
            }
        }
        slots.slots.retain(|slot| retained == Some(slot.as_str()));
        if slots.slots.is_empty() {
            self.settings.delete("access-key-slots")?;
        } else {
            self.settings.save("access-key-slots", &slots)?;
        }
        Ok(())
    }
}

impl CredentialStore for Store {
    fn load(&self) -> Pending<'_, Option<Credentials>> {
        Box::pin(logged("Load Access Credentials", async move {
            let _guard = self.commit.lock().map_err(|_| io::Error::other("Load Access Credentials: Store Lock Failed"))?;
            let Some(value) = self.settings.get::<Snapshot>("access")? else { return Ok(None) };
            let private_key = Zeroizing::new(self.key(&value.key_slot)?.get_password()?);
            Ok(Some(Credentials {
                revision: value.revision,
                listener_revision: value.listener_revision,
                listener: value.listener.ok_or_else(|| io::Error::other("Load Access Credentials: Missing Listener"))?,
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
            let previous = self.settings.get::<Snapshot>("access")?;
            if previous.as_ref().map_or(0, |value| value.revision) != expected_revision {
                return Err(io::Error::other("Commit Access Credentials: Get Again and Retry the Revision").into());
            }
            let key_slot = Uuid::now_v7().to_string();
            let key = self.key(&key_slot)?;
            let private_key = Zeroizing::new(value.private_key_pem);
            // Persist Ownership Before Crossing Into the Native Credential Store.
            let mut slots = self.settings.get::<KeySlots>("access-key-slots")?.unwrap_or_default();
            if let Some(previous) = &previous
                && !slots.slots.contains(&previous.key_slot)
            {
                slots.slots.push(previous.key_slot.clone());
            }
            slots.slots.push(key_slot.clone());
            self.settings.save("access-key-slots", &slots)?;
            key.set_password(&private_key)?;
            let snapshot = Snapshot {
                revision: value.revision,
                listener_revision: value.listener_revision,
                listener: Some(value.listener),
                certificate_pem: value.certificate_pem,
                key_slot,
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
            match self.settings.compare("access", previous.as_ref(), &snapshot) {
                Ok(true) => {}
                outcome => {
                    if let Err(error) = key.delete_credential()
                        && !matches!(error, keyring::Error::NoEntry)
                    {
                        tracing::warn!(%error, "Remove Unpublished Access Key: Retained Its Cleanup Intent");
                    }
                    return match outcome {
                        Err(error) => Err(error.into()),
                        _ => Err(io::Error::other("Commit Access Credentials: Get Again and Retry the Revision").into()),
                    };
                }
            }
            if let Err(error) = self.remove_keys(Some(&snapshot.key_slot)) {
                tracing::warn!(%error, "Remove Retired Access Key: Retained Its Cleanup Intent");
            }
            Ok(())
        }))
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// The Library Reports Only That the Credential Store Was Unavailable; the Host Log Keeps the Cause.
async fn logged<T, E: Display>(action: &'static str, work: impl Future<Output = Result<T, E>>) -> Result<T, E> {
    let result = work.await;
    if let Err(error) = &result {
        tracing::error!(%error, "{action}");
    }
    result
}

/* === Tests === */
