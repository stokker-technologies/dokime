// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{shell::Layout, updates::Preferences};
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Density {
    Compact,
    #[default]
    Comfortable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Personal {
    pub theme: Theme,
    pub density: Density,
    pub connect_timeout_ms: u64,
    pub request_timeout_ms: u64,
    pub window: Layout,
    pub updates: Preferences,
}

impl Default for Personal {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            density: Density::Comfortable,
            connect_timeout_ms: 30000,
            request_timeout_ms: 30000,
            window: Layout::default(),
            updates: Preferences::default(),
        }
    }
}

pub(crate) fn load(root: &Path) -> io::Result<Personal> {
    let text = match fs::read_to_string(root.join("settings.toml")) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Personal::default()),
        Err(e) => return Err(e),
    };
    let settings: Personal = toml::from_str(&text).map_err(|e| io::Error::other(format!("Correct settings.toml. {}", e.message())))?;
    if settings.connect_timeout_ms == 0 || settings.request_timeout_ms == 0 || !(200.0..=360.0).contains(&settings.window.sidebar) {
        return Err(io::Error::other("Check timeouts and sidebar width in settings.toml."));
    }
    Ok(settings)
}

pub(crate) fn save(root: &Path, change: impl FnOnce(&mut Personal)) -> io::Result<Personal> {
    static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut value = load(root)?;
    change(&mut value);
    let text = toml::to_string_pretty(&value).map_err(io::Error::other)?;
    harmos_runtime::filesystem::publication::write(&root.join("settings.toml"), text.as_bytes())?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn personal_changes_never_replace_invalid_or_legacy_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("settings.toml");
        fs::write(root.join("settings.json"), "legacy").unwrap();
        fs::write(&file, "future = true").unwrap();
        assert_eq!(load(root).unwrap(), Personal::default());
        save(root, |v| v.updates.automatic = false).unwrap();
        assert!(!load(root).unwrap().updates.automatic);
        fs::write(&file, "[updates").unwrap();
        assert!(save(root, |v| v.theme = Theme::Dark).is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "[updates");
        assert_eq!(fs::read_to_string(root.join("settings.json")).unwrap(), "legacy");
    }
}
