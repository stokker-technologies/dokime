/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Move a Host Root Saved Before Evidence Had Its Own Folder Into the Current Layout

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::path::Path;
// Third Party Imports
use dokime_protocol::host::ApplicationSettings;
use dokime_protocol::host::storage::StorageSources;
use dokime_protocol::model::Metadata;
use harmos_protocol::host::PluginEntry;
use harmos_protocol::host::access::ListenerValue;
use harmos_protocol::model::SettingValues;
use prost::Message;
use serde::{Deserialize, Serialize};
// Local Imports
use super::plugin_folder::{self, Adopted};
use crate::{Error, Result};
use dokime_operations::host::credentials::{CredentialNamespace, Entry, Vault};
use dokime_storage::earlier::Earlier;
use dokime_storage::persisted::Administration;
use dokime_storage::settings::{Reflected, Settings};

/* === Constants === */

const PLUGIN_REGISTRY: &str = "harmos.plugins.registry";
const SECRETS: &str = "secrets";
const SECRET_KEY_SLOTS: &str = "secret-key-slots";
const ACCESS: &str = "access";
const ACCESS_KEY_SLOTS: &str = "access-key-slots";

/* === Structs === */

/// The Secret Catalog as the Administration Table Held It; `settings.toml` Keeps the Same Fields.
#[derive(Clone, PartialEq, Message, Serialize)]
struct Secrets {
    #[prost(uint64, tag = "1")]
    generation: u64,

    #[prost(string, tag = "3")]
    host_id: String,

    #[prost(message, repeated, tag = "2")]
    entries: Vec<SecretSlot>,
}

#[derive(Clone, PartialEq, Message, Serialize)]
struct SecretSlot {
    #[prost(message, optional, tag = "1")]
    #[serde(with = "dokime_storage::settings::message::option")]
    metadata: Option<Metadata>,

    #[prost(string, tag = "2")]
    slot: String,
}

#[derive(Clone, PartialEq, Message, Serialize)]
struct SecretKeySlots {
    #[prost(string, tag = "1")]
    host_id: String,

    #[prost(string, repeated, tag = "2")]
    slots: Vec<String>,
}

#[derive(Clone, PartialEq, Message, Serialize)]
struct Access {
    #[prost(uint64, tag = "1")]
    revision: u64,

    #[prost(uint64, tag = "2")]
    listener_revision: u64,

    #[prost(message, optional, tag = "3")]
    #[serde(with = "dokime_storage::settings::message::option")]
    listener: Option<ListenerValue>,

    #[prost(string, tag = "4")]
    certificate_pem: String,

    #[prost(string, tag = "5")]
    key_slot: String,

    #[prost(message, repeated, tag = "6")]
    pairings: Vec<AccessPairing>,
}

#[derive(Clone, PartialEq, Message, Serialize)]
struct AccessPairing {
    #[prost(string, tag = "1")]
    id: String,

    #[prost(string, tag = "2")]
    label: String,

    #[prost(bytes = "vec", tag = "3")]
    credential_sha256: Vec<u8>,
}

#[derive(Clone, PartialEq, Message, Serialize)]
struct AccessKeySlots {
    #[prost(string, repeated, tag = "1")]
    slots: Vec<String>,
}

/// The Harmos Plugin Registry Object, Kept by Earlier Harmos Releases.
#[derive(harmos_domain::Message, Clone, Debug)]
struct RegistryObject {
    id: String,
    payload: Vec<u8>,
}

#[derive(Deserialize)]
struct Registry {
    entries: BTreeMap<String, RegistryEntry>,
}

#[derive(Deserialize)]
struct RegistryEntry {
    entry: Vec<u8>,

    #[serde(default)]
    settings: Vec<u8>,
}

/// The Stored Bundle Length an Earlier Managed Entry Carried in Its Placement's Content Reference.
#[derive(Clone, PartialEq, Message)]
struct EarlierEntry {
    #[prost(message, optional, tag = "2")]
    placement: Option<EarlierPlacement>,
}

#[derive(Clone, PartialEq, Message)]
struct EarlierPlacement {
    #[prost(message, optional, tag = "1")]
    managed: Option<EarlierManaged>,
}

#[derive(Clone, PartialEq, Message)]
struct EarlierManaged {
    #[prost(message, optional, tag = "1")]
    content: Option<EarlierContent>,
}

#[derive(Clone, PartialEq, Message)]
struct EarlierContent {
    #[prost(uint64, tag = "3")]
    length: u64,
}

/* === Implementations === */

impl EarlierEntry {
    fn length(&self) -> u64 {
        self.placement
            .as_ref()
            .and_then(|placement| placement.managed.as_ref())
            .and_then(|managed| managed.content.as_ref())
            .map_or(0, |content| content.length)
    }
}

/* === Public Functions === */

/// Move an Earlier Root's Settings, Credentials Catalog and Plugins Into `settings.toml` and the Plugins Folder, Then
/// Its Database and Stream Files Into the Evidence Folder. Repeating It After an Interruption Finishes the Move.
pub(super) fn adopt(root: &Path) -> Result<()> {
    let Some(earlier) = Earlier::open(root)? else { return Ok(()) };
    tracing::info!(root = %root.display(), "Move the Host Root Into Its Current Layout");
    let settings = Settings::open(root)?;
    administration::<Secrets>(&earlier, &settings, SECRETS)?;
    administration::<SecretKeySlots>(&earlier, &settings, SECRET_KEY_SLOTS)?;
    administration::<Access>(&earlier, &settings, ACCESS)?;
    administration::<AccessKeySlots>(&earlier, &settings, ACCESS_KEY_SLOTS)?;
    for payload in earlier.objects(<Administration as harmos_domain::Identified>::ID)? {
        let object = <Administration as harmos_domain::Message>::decode(&payload).map_err(|source| invalid("Settings", source))?;
        match object.key.as_str() {
            "preferences" => settings.save(&object.key, &Reflected(ApplicationSettings::decode(object.payload.as_slice())?))?,
            "storage-sources" => settings.save(&object.key, &Reflected(StorageSources::decode(object.payload.as_slice())?))?,
            _ => {}
        }
    }
    let mut adopted = Vec::new();
    for payload in earlier.objects(PLUGIN_REGISTRY)? {
        let object = <RegistryObject as harmos_domain::Message>::decode(&payload).map_err(|source| invalid("Plugins", source))?;
        let registry: Registry = serde_json::from_slice(&object.payload).map_err(|source| invalid("Plugins", source))?;
        for (name, saved) in registry.entries {
            let entry = PluginEntry::decode(saved.entry.as_slice())?;
            let length = EarlierEntry::decode(saved.entry.as_slice())?.length();
            let settings = (!saved.settings.is_empty()).then(|| SettingValues::decode(saved.settings.as_slice())).transpose()?;
            adopted.push(Adopted { name, entry, length, settings });
        }
    }
    plugin_folder::adopt(root, &settings, adopted, |length, sha256| Ok(earlier.file(length, sha256)?))?;
    // Until Here the Earlier Root Is Untouched Apart From New Files; a Failure Leaves It Readable by the Earlier Release.
    earlier.finish()?;
    plugin_folder::clear_unpacked(root)?;
    Ok(())
}

/// Move Credential Values From Earlier Random Keyring Slots Into the Vault, Then Forget the Slots and Their Journals.
///
/// Call it only once this folder's root claim is held: a copy must never take the original's keyring entries.
/// Catalogs that name another backend keep their metadata, and the entries they name are left untouched.
pub(crate) fn adopt_credential_slots(settings: &Settings, namespace: &CredentialNamespace, backend_id: &str) -> Result<()> {
    let vault = Vault::new(namespace, backend_id);
    let slot = |owner: &str, host: &str, slot: &str| Entry::new(&namespace.service(owner), &format!("{host}:{slot}"));
    let unavailable =
        |error: keyring::Error| Error::Invalid(format!("Move Saved Credentials: Unlock the Credential Store and Retry: {error}"));
    // Every Slot Is Recorded in Its Journal Before the Catalog Stops Naming It, So an Interrupted Move Still Removes It.
    if let Some(mut catalog) = settings.get::<toml::Table>(SECRETS)?
        && catalog.contains_key("host_id")
    {
        let host = catalog.remove("host_id").and_then(|host| host.as_str().map(str::to_owned)).filter(|host| !host.is_empty());
        let host = host.unwrap_or_else(|| backend_id.to_owned());
        let mut journal: toml::Table = settings.get(SECRET_KEY_SLOTS)?.unwrap_or_default();
        let mut slots: Vec<toml::Value> = journal.remove("slots").and_then(|slots| slots.as_array().cloned()).unwrap_or_default();
        let mut entries = Vec::new();
        for entry in catalog.remove("entries").and_then(|entries| entries.as_array().cloned()).unwrap_or_default() {
            let Some(mut entry) = entry.as_table().cloned() else { continue };
            let (Some(metadata), Some(name)) = (entry.remove("metadata"), entry.remove("slot")) else { continue };
            let identifier = metadata.get("identifier").and_then(|value| value.as_str()).unwrap_or_default().to_owned();
            if host == backend_id {
                match slot("shared-secrets", &host, name.as_str().unwrap_or_default()).and_then(|entry| entry.get_password()) {
                    Ok(value) => vault.set(&format!("secret:{identifier}"), &zeroize::Zeroizing::new(value)).map_err(unavailable)?,
                    Err(keyring::Error::NoEntry) => {}
                    Err(error) => return Err(unavailable(error)),
                }
                slots.push(name);
            }
            entries.push(metadata);
        }
        journal.insert("host_id".into(), host.clone().into());
        journal.insert("slots".into(), slots.into());
        settings.save(SECRET_KEY_SLOTS, &journal)?;
        catalog.insert("entries".into(), entries.into());
        settings.save(SECRETS, &catalog)?;
    }
    if let Some(journal) = settings.get::<toml::Table>(SECRET_KEY_SLOTS)? {
        let host = journal.get("host_id").and_then(|host| host.as_str()).filter(|host| !host.is_empty()).unwrap_or(backend_id);
        if host == backend_id {
            for name in journal.get("slots").and_then(|slots| slots.as_array()).into_iter().flatten() {
                let _ = slot("shared-secrets", host, name.as_str().unwrap_or_default()).and_then(|entry| entry.delete_credential());
            }
        }
        settings.delete(SECRET_KEY_SLOTS)?;
    }
    if let Some(mut access) = settings.get::<toml::Table>(ACCESS)?
        && let Some(name) = access.get("key_slot").and_then(|name| name.as_str()).map(str::to_owned)
    {
        let revision = access.get("revision").and_then(|revision| revision.as_integer()).unwrap_or_default();
        let mut journal: toml::Table = settings.get(ACCESS_KEY_SLOTS)?.unwrap_or_default();
        let mut slots = journal.remove("slots").and_then(|slots| slots.as_array().cloned()).unwrap_or_default();
        match slot("access", backend_id, &name).and_then(|entry| entry.get_password()) {
            Ok(key) => vault.set(&format!("access:{revision}"), &zeroize::Zeroizing::new(key)).map_err(unavailable)?,
            Err(keyring::Error::NoEntry) => {}
            Err(error) => return Err(unavailable(error)),
        }
        slots.push(name.into());
        journal.insert("slots".into(), slots.into());
        settings.save(ACCESS_KEY_SLOTS, &journal)?;
        access.remove("key_slot");
        settings.save(ACCESS, &access)?;
    }
    if let Some(journal) = settings.get::<toml::Table>(ACCESS_KEY_SLOTS)? {
        for name in journal.get("slots").and_then(|slots| slots.as_array()).into_iter().flatten() {
            let _ = slot("access", backend_id, name.as_str().unwrap_or_default()).and_then(|entry| entry.delete_credential());
        }
        settings.delete(ACCESS_KEY_SLOTS)?;
    }
    Ok(())
}

/* === Private Functions === */

fn administration<T: Message + Default + Serialize>(earlier: &Earlier, settings: &Settings, key: &str) -> Result<()> {
    if let Some(payload) = earlier.administration(key)? {
        settings.save(key, &T::decode(payload.as_slice())?)?;
    }
    Ok(())
}

fn invalid(part: &str, source: impl std::fmt::Display) -> Error {
    Error::Invalid(format!("Move the Host Root's {part}: {source}; Back Up and Reset This Root"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    /// An Earlier Root in Its Original Layout, With This Payload as Its Secret Catalog.
    fn earlier_root(secrets: &[u8]) -> (tempfile::TempDir, String) {
        let root = tempfile::tempdir().unwrap();
        // A Fresh Store, Moved Back to the Root, Is a Root in the Earlier Layout.
        drop(dokime_storage::Store::open(root.path()).unwrap());
        let evidence = root.path().join(dokime_storage::EVIDENCE);
        for name in std::fs::read_dir(&evidence).unwrap() {
            let name = name.unwrap().file_name();
            std::fs::rename(evidence.join(&name), root.path().join(&name)).unwrap();
        }
        std::fs::remove_dir(&evidence).unwrap();
        let database = rusqlite::Connection::open(root.path().join(dokime_storage::DATABASE)).unwrap();
        database.execute("INSERT INTO administration VALUES(?1,?2)", rusqlite::params![SECRETS, secrets]).unwrap();
        let identity = std::fs::read_to_string(root.path().join(dokime_storage::IDENTITY)).unwrap();
        (root, identity)
    }

    #[test]
    fn a_failed_move_leaves_the_earlier_root_in_place() {
        let (root, _) = earlier_root(&[0xff, 0xff, 0xff]);
        assert!(adopt(root.path()).is_err());
        assert!(root.path().join(dokime_storage::DATABASE).is_file());
        assert!(!root.path().join(dokime_storage::EVIDENCE).exists());
    }

    #[test]
    fn earlier_roots_move_their_catalogs_into_settings_and_their_database_into_evidence() {
        let secrets = Secrets {
            generation: 3,
            host_id: String::new(),
            entries: vec![SecretSlot {
                metadata: Some(Metadata {
                    identifier: "api-token".into(),
                    ..Default::default()
                }),
                slot: "slot-1".into(),
            }],
        };
        let (root, identity) = earlier_root(&secrets.encode_to_vec());
        adopt(root.path()).unwrap();
        let settings = Settings::open(root.path()).unwrap();
        let saved: serde_json::Value = settings.get(SECRETS).unwrap().unwrap();
        assert_eq!(saved["generation"].as_i64(), Some(3));
        assert_eq!(saved["entries"][0]["metadata"]["identifier"].as_str(), Some("api-token"));
        assert!(!root.path().join(dokime_storage::DATABASE).exists());
        // The Store Opens the Moved Database Under the Same Identity, and a Second Pass Has Nothing Left to Move.
        let store = dokime_storage::Store::open(root.path()).unwrap();
        assert_eq!(store.identity(), identity);
        drop(store);
        adopt(root.path()).unwrap();
    }
}
