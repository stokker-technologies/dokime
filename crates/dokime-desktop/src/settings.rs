/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Native Desktop Settings: Remembered Parameters and Update Selection

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

// Third Party Imports
use harmos_runtime::filesystem::publication;
use serde::{Deserialize, Serialize};

// Local Imports
use dokime_packaging::organization::policy::Mode;

/* === Constants === */

const MAX_PARAMETER_BYTES: usize = 1024 * 1024;

const MAX_UPDATE_BYTES: usize = 16_384;

/// Every Section at Its Own Bound, Plus Room for the Keys.
const MAX_BYTES: usize = MAX_PARAMETER_BYTES + MAX_UPDATE_BYTES + 4096;

/* === Macros === */

/* === Type Aliases === */

/// Stable Template ID, Then Stable Parameter ID, Then the Edited Raw Input.
pub type Values = BTreeMap<String, BTreeMap<String, Value>>;

/* === Structs === */

/// The settings file; an absent key is its default and an unknown key is ignored.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopSettings {
    /// Absent until the operator first edits a parameter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Values>,

    /// Absent until the operator first chooses an update source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updates: Option<UpdateSelection>,

    /// Who runs the tests from this app; absent means the signed-in OS user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
}

/// One remembered parameter input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Value {
    pub raw: String,

    #[serde(rename = "valueType")]
    pub value_type: String,

    pub unit: Option<String>,
}

/// The update mode and source the operator chose among the organization's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSelection {
    pub mode: Mode,
    pub source: Option<String>,
}

/// The one writer: each change reads, edits and publishes the whole file under one lock.
#[derive(Debug)]
pub struct Store {
    path: PathBuf,
    serial: Mutex<()>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn new(path: PathBuf) -> Self {
        Self { path, serial: Mutex::new(()) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the file, applies the change and publishes the result; a file that cannot be read is left as it is.
    pub fn update<T>(&self, change: impl FnOnce(&mut DesktopSettings) -> io::Result<T>) -> io::Result<T> {
        let _serial = self.serial.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = load(&self.path)?;
        let result = change(&mut settings)?;
        validate(&settings)?;
        let bytes = serde_json::to_vec(&settings).map_err(io::Error::other)?;
        publication::write(&self.path, &bytes)?;
        Ok(result)
    }
}

/* === Public Functions === */

/// The operator this app names on the cycles and executions it creates; empty lets the host use
/// the signed-in OS user.
pub fn operator() -> String {
    crate::paths::ApplicationPaths::resolve(crate::paths::DEFAULT_APPLICATION_ID)
        .ok()
        .and_then(|paths| load(&path(&paths.root)).ok())
        .and_then(|settings| settings.operator)
        .unwrap_or_default()
}

/// The desktop's one settings file.
pub fn path(root: &Path) -> PathBuf {
    root.join("settings.json")
}

/// The saved settings; an absent file is the defaults.
pub fn load(path: &Path) -> io::Result<DesktopSettings> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(DesktopSettings::default()),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(invalid(format!("Read Desktop Settings: Correct or Remove {}", path.display())));
    }
    let settings: DesktopSettings = serde_json::from_slice(&bytes)
        .map_err(|error| invalid(format!("Read Desktop Settings: Correct or Remove {}: {error}", path.display())))?;
    validate(&settings)?;
    Ok(settings)
}

/* === Private Functions === */

fn validate(settings: &DesktopSettings) -> io::Result<()> {
    if let Some(values) = &settings.parameters {
        validate_parameters(values)?;
    }
    if let Some(updates) = &settings.updates
        && serde_json::to_vec(updates).map_err(io::Error::other)?.len() > MAX_UPDATE_BYTES
    {
        return Err(invalid("Save Update Selection: Keep It Within Its Byte Budget".into()));
    }
    Ok(())
}

fn validate_parameters(values: &Values) -> io::Result<()> {
    let valid_id = |id: &str| !id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control);
    let count = values.values().map(BTreeMap::len).sum::<usize>();
    if values.len() > 4096
        || count > 4096
        || values.iter().any(|(template, parameters)| {
            !valid_id(template)
                || parameters.iter().any(|(id, value)| {
                    !valid_id(id)
                        || value.raw.len() > 8192
                        || !valid_id(&value.value_type)
                        || value.unit.as_ref().is_some_and(|unit| unit.len() > 256)
                })
        })
    {
        return Err(invalid("Save Remembered Parameters: Correct the Invalid Values".into()));
    }
    if serde_json::to_vec(values).map_err(io::Error::other)?.len() > MAX_PARAMETER_BYTES {
        return Err(invalid("Save Remembered Parameters: Keep Them Under 1 MiB".into()));
    }
    Ok(())
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{DesktopSettings, Store, UpdateSelection, Value, load, path};
    use dokime_packaging::organization::policy::Mode;
    use std::collections::BTreeMap;
    use std::fs;

    #[test]
    fn settings_default_persist_ignore_unknown_keys_and_refuse_invalid_values() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(path(root.path()));
        assert_eq!(load(store.path()).unwrap(), DesktopSettings::default());
        fs::write(store.path(), br#"{"interval_window_ms":250,"capture_folders":["D:/device"]}"#).unwrap();
        assert_eq!(load(store.path()).unwrap(), DesktopSettings::default());
        fs::write(store.path(), br#"{"parameters":{"":{}}}"#).unwrap();
        assert!(load(store.path()).is_err());
        assert!(store.update(|_| Ok(())).is_err());
        assert_eq!(fs::read(store.path()).unwrap(), br#"{"parameters":{"":{}}}"#);
    }

    #[test]
    fn section_updates_preserve_the_other_saved_settings() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(path(root.path()));
        let parameters = BTreeMap::from([(
            "template".into(),
            BTreeMap::from([(
                "voltage".into(),
                Value {
                    raw: "115".into(),
                    value_type: "int".into(),
                    unit: Some("V".into()),
                },
            )]),
        )]);
        store
            .update(|settings| {
                settings.parameters = Some(parameters.clone());
                settings.updates = Some(UpdateSelection { mode: Mode::Disabled, source: None });
                Ok(())
            })
            .unwrap();
        store
            .update(|settings| {
                settings.updates = None;
                Ok(())
            })
            .unwrap();

        let saved = load(store.path()).unwrap();
        assert_eq!(saved.parameters, Some(parameters));
        assert_eq!(saved.updates, None);
    }
}
