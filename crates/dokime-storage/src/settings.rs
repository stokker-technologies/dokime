/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Settings File

/* === Modules === */

/// Serde Adapters That Write Protocol Messages Through Their Reflected Field Names.
pub mod message {
    use prost_reflect::{DynamicMessage, ReflectMessage, SerializeOptions};
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};

    pub fn serialize<T: ReflectMessage, S: Serializer>(value: &T, serializer: S) -> Result<S::Ok, S::Error> {
        let options = SerializeOptions::new().use_proto_field_name(true).stringify_64_bit_integers(false);
        value.transcode_to_dynamic().serialize_with_options(serializer, &options)
    }

    pub fn deserialize<'de, T: ReflectMessage + Default, D: Deserializer<'de>>(deserializer: D) -> Result<T, D::Error> {
        let descriptor = T::default().descriptor();
        DynamicMessage::deserialize(descriptor, deserializer)?.transcode_to::<T>().map_err(D::Error::custom)
    }

    /// The Same Adapter for an Optional Message; an Absent Message Leaves Its Key Out.
    pub mod option {
        use super::*;

        pub fn serialize<T: ReflectMessage, S: Serializer>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error> {
            value.as_ref().map(Wrapped).serialize(serializer)
        }

        pub fn deserialize<'de, T: ReflectMessage + Default, D: Deserializer<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
            Ok(Option::<Owned<T>>::deserialize(deserializer)?.map(|owned| owned.0))
        }

        struct Wrapped<'a, T>(&'a T);
        impl<T: ReflectMessage> Serialize for Wrapped<'_, T> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                super::serialize(self.0, serializer)
            }
        }

        struct Owned<T>(T);
        impl<'de, T: ReflectMessage + Default> Deserialize<'de> for Owned<T> {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                super::deserialize(deserializer).map(Owned)
            }
        }
    }
}

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

// Third Party Imports
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

// Local Imports
use crate::{Error, Result};

/* === Constants === */

/// The Host's Own Settings, Kept Beside `backend-id` and Outside the Evidence It Survives.
pub const FILE: &str = "settings.toml";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Table per Setting in the Host Root's `settings.toml`.
///
/// The host lease makes this process the file's only writer. Every read goes to the file, so an operator's edit
/// between writes is seen; every write replaces the whole file atomically.
#[derive(Clone, Debug)]
pub struct Settings {
    path: PathBuf,
    write: Arc<Mutex<()>>,
    /// The Request That Last Replaced Each Setting, So Its Retry Is Answered Without Being Refused as Stale.
    requests: Arc<Mutex<HashMap<String, String>>>,
}

/// A Protocol Message Saved Whole as One Setting, Written Through Its Reflected Field Names.
#[derive(Clone, Debug, PartialEq)]
pub struct Reflected<T>(pub T);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl<T: prost_reflect::ReflectMessage> Serialize for Reflected<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        message::serialize(&self.0, serializer)
    }
}

impl<'de, T: prost_reflect::ReflectMessage + Default> serde::Deserialize<'de> for Reflected<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        message::deserialize(deserializer).map(Reflected)
    }
}

impl Settings {
    pub fn open(root: &Path) -> Result<Self> {
        let settings = Self {
            path: root.join(FILE),
            write: Arc::default(),
            requests: Arc::default(),
        };
        settings.document()?;
        Ok(settings)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The Setting Saved Under This Key, If Any.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.document()?.remove(key).map(|value| value.try_into().map_err(|error| self.invalid(format!("{key}: {error}")))).transpose()
    }

    /// The Setting and Its Revision: a Digest of the Saved Table, Empty When Nothing Is Saved.
    pub fn revised<T: DeserializeOwned>(&self, key: &str) -> Result<(Option<T>, Vec<u8>)> {
        let Some(value) = self.document()?.remove(key) else { return Ok((None, Vec::new())) };
        let revision = revision(&value);
        let value = value.try_into().map_err(|error| self.invalid(format!("{key}: {error}")))?;
        Ok((Some(value), revision))
    }

    pub fn save<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let value = self.value(key, value)?;
        let _write = self.write.lock().map_err(|_| self.invalid("A Previous Write Panicked".into()))?;
        let mut document = self.document()?;
        document.insert(key.into(), value);
        self.write(&document)
    }

    /// Saves the Setting Only While the Saved Revision Still Matches; Returns the New Revision.
    ///
    /// A non-empty request id that last replaced this setting is a retry: it returns the current revision
    /// without writing, whatever revision it expected.
    pub fn replace<T: Serialize>(&self, key: &str, expected: &[u8], value: &T, request_id: &str) -> Result<Option<Vec<u8>>> {
        let value = self.value(key, value)?;
        let _write = self.write.lock().map_err(|_| self.invalid("A Previous Write Panicked".into()))?;
        let mut document = self.document()?;
        let current = document.get(key).map(revision).unwrap_or_default();
        let mut requests = self.requests.lock().map_err(|_| self.invalid("A Previous Write Panicked".into()))?;
        if !request_id.is_empty() && requests.get(key).is_some_and(|last| last == request_id) {
            return Ok(Some(current));
        }
        if current != expected {
            return Ok(None);
        }
        let saved = revision(&value);
        document.insert(key.into(), value);
        self.write(&document)?;
        requests.insert(key.into(), request_id.into());
        Ok(Some(saved))
    }

    /// Saves the Setting Only While the Saved Value Still Equals the Expected One.
    pub fn compare<T: Serialize>(&self, key: &str, expected: Option<&T>, value: &T) -> Result<bool> {
        let expected = expected.map(|expected| self.value(key, expected)).transpose()?;
        let value = self.value(key, value)?;
        let _write = self.write.lock().map_err(|_| self.invalid("A Previous Write Panicked".into()))?;
        let mut document = self.document()?;
        if document.get(key) != expected.as_ref() {
            return Ok(false);
        }
        document.insert(key.into(), value);
        self.write(&document)?;
        Ok(true)
    }

    pub fn delete(&self, key: &str) -> Result<()> {
        let _write = self.write.lock().map_err(|_| self.invalid("A Previous Write Panicked".into()))?;
        let mut document = self.document()?;
        if document.remove(key).is_some() {
            self.write(&document)?;
        }
        Ok(())
    }

    pub fn contains(&self, key: &str) -> Result<bool> {
        Ok(self.document()?.contains_key(key))
    }

    fn document(&self) -> Result<toml::Table> {
        match fs::read_to_string(&self.path) {
            Ok(text) => text.parse().map_err(|error: toml::de::Error| self.invalid(error.message().into())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(toml::Table::new()),
            Err(error) => Err(error.into()),
        }
    }

    fn value<T: Serialize>(&self, key: &str, value: &T) -> Result<toml::Value> {
        toml::Value::try_from(value).map_err(|error| self.invalid(format!("{key}: {error}")))
    }

    fn write(&self, document: &toml::Table) -> Result<()> {
        let text = toml::to_string_pretty(document).map_err(|error| self.invalid(error.to_string()))?;
        let partial = self.path.with_extension("toml.partial");
        let mut file = fs::File::create(&partial)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&partial, &self.path)?;
        Ok(())
    }

    fn invalid(&self, reason: String) -> Error {
        Error::Settings {
            path: self.path.display().to_string(),
            reason,
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn revision(value: &toml::Value) -> Vec<u8> {
    Sha256::digest(value.to_string().as_bytes())[..16].to_vec()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::Metadata;
    use serde::Deserialize;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Entry {
        slot: String,
        #[serde(with = "message::option", default)]
        metadata: Option<Metadata>,
    }

    #[test]
    fn settings_round_trip_messages_and_refuse_stale_revisions() {
        let root = tempfile::tempdir().unwrap();
        let settings = Settings::open(root.path()).unwrap();
        assert_eq!(settings.revised::<Entry>("secret").unwrap(), (None, Vec::new()));
        let entry = Entry {
            slot: "a".into(),
            metadata: Some(Metadata {
                label: "Bench Token".into(),
                ..Default::default()
            }),
        };
        let revision = settings.replace("secret", &[], &entry, "first").unwrap().unwrap();
        assert!(settings.replace("secret", &[], &entry, "second").unwrap().is_none());
        assert_eq!(settings.replace("secret", &[], &entry, "first").unwrap(), Some(revision.clone()));
        assert_eq!(settings.revised::<Entry>("secret").unwrap(), (Some(entry), revision));
        let text = fs::read_to_string(root.path().join(FILE)).unwrap();
        assert!(text.contains("label = \"Bench Token\""), "{text}");
        assert!(!settings.compare("secret", None, &Entry { slot: "b".into(), metadata: None }).unwrap());
        settings.delete("secret").unwrap();
        assert!(!settings.contains("secret").unwrap());
    }
}
