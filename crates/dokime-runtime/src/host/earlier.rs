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
            let settings = (!saved.settings.is_empty()).then(|| SettingValues::decode(saved.settings.as_slice())).transpose()?;
            adopted.push(Adopted { name, entry, settings });
        }
    }
    plugin_folder::adopt(root, &settings, adopted, |length, sha256| Ok(earlier.file(length, sha256)?))?;
    // Until Here the Earlier Root Is Untouched Apart From New Files; a Failure Leaves It Readable by the Earlier Release.
    earlier.finish()?;
    plugin_folder::clear_unpacked(root)?;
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
