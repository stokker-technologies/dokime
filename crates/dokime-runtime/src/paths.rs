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

pub use dokime_packaging::DEFAULT_APPLICATION_ID;

/* === Imports === */

// Standard Library Imports
use std::{
    env, fs, io, path,
    path::{Path, PathBuf},
};

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
pub struct ApplicationPaths {
    pub root: PathBuf,
    logs: PathBuf,
    pub distribution: DistributionIdentity,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DistributionIdentity {
    pub schema: u32,
    pub identifier: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("distribution identity requires schema 1 and a lowercase reverse-DNS identifier")]
pub struct DistributionIdentityError;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl DistributionIdentity {
    pub fn new(identifier: impl Into<String>) -> Result<Self, DistributionIdentityError> {
        let identity = Self { schema: 1, identifier: identifier.into() };
        identity.validate()?;
        Ok(identity)
    }

    pub fn validate(&self) -> Result<(), DistributionIdentityError> {
        let identifier = &self.identifier;
        let valid = identifier.len() <= 253
            && identifier.contains('.')
            && identifier.split('.').all(|label| {
                let bytes = label.as_bytes();
                let start = bytes.first().is_some_and(u8::is_ascii_alphanumeric);
                let end = bytes.last().is_some_and(u8::is_ascii_alphanumeric);
                let characters = bytes.iter().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-');
                start && end && label.len() <= 63 && characters
            });
        if self.schema != 1 || !valid {
            return Err(DistributionIdentityError);
        }
        Ok(())
    }

    pub fn slug(&self) -> String {
        self.identifier.replace('.', "-")
    }
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ApplicationPaths {
    pub fn resolve(application_id: &str) -> io::Result<Self> {
        let executable = env::current_exe()?;
        Self::resolve_for(&executable, application_id, None)
    }

    pub fn resolve_for(executable: &Path, compiled_identifier: &str, root: Option<PathBuf>) -> io::Result<Self> {
        let identity = distribution_identity(executable, compiled_identifier)?;
        Self::resolve_identifier(&identity.identifier, root)
    }

    pub fn resolve_identifier(identifier: &str, root: Option<PathBuf>) -> io::Result<Self> {
        let root = match root {
            Some(root) => Some(root),
            None => env::var_os("DOKIME_APPLICATION_ROOT").filter(|value| !value.is_empty()).map(PathBuf::from),
        };
        let environment = |key: &str| env::var_os(key).map(PathBuf::from);
        Self::resolve_with(identifier, root, env::consts::OS, environment)
    }

    /// The installed distribution's data folder, ignoring both root overrides.
    pub(crate) fn installed_data() -> Option<PathBuf> {
        let identity = distribution_identity(&env::current_exe().ok()?, DEFAULT_APPLICATION_ID).ok()?;
        Self::resolve_with(&identity.identifier, None, env::consts::OS, |key| env::var_os(key).map(PathBuf::from))
            .ok()
            .map(|paths| paths.default_data())
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let logs = root.join("logs");
        Self {
            root,
            logs,
            distribution: DistributionIdentity::new(DEFAULT_APPLICATION_ID).expect("valid compiled identity"),
        }
    }

    pub fn logs(&self) -> PathBuf {
        self.logs.clone()
    }

    pub fn plugins(&self) -> PathBuf {
        self.default_data().join(crate::layout::PLUGINS)
    }

    pub fn cache(&self) -> PathBuf {
        self.root.join("cache")
    }

    pub fn default_data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn resolve_with(application_id: &str, root: Option<PathBuf>, system: &str, get: impl Fn(&str) -> Option<PathBuf>) -> io::Result<Self> {
        let distribution = DistributionIdentity::new(application_id).map_err(io::Error::other)?;
        if let Some(root) = root {
            let root = path::absolute(root)?;
            let mut paths = Self::new(root);
            paths.distribution = distribution;
            return Ok(paths);
        }
        let absolute = |key| {
            let path = get(key)?;
            path.is_absolute().then_some(path)
        };
        let home = absolute("HOME");
        let base = match system {
            "windows" => absolute("LOCALAPPDATA"),
            "macos" => home.as_ref().map(|home| home.join("Library/Application Support")),
            _ => absolute("XDG_DATA_HOME").or_else(|| home.as_ref().map(|home| home.join(".local/share"))),
        };
        let base = base.ok_or_else(|| io::Error::other("the application data home must be an absolute directory"))?;
        let mut paths = Self::new(base.join(application_id));
        paths.distribution = distribution;
        match system {
            "windows" => {}
            "macos" => paths.logs = home.unwrap_or_default().join("Library/Logs").join(application_id),
            _ => {
                let state = absolute("XDG_STATE_HOME").or_else(|| home.map(|home| home.join(".local/state")));
                let state = state.ok_or_else(|| io::Error::other("XDG_STATE_HOME or HOME must be an absolute directory"))?;
                paths.logs = state.join(application_id).join("logs");
            }
        }
        Ok(paths)
    }
}

/* === Public Functions === */

pub fn distribution_identity(executable: &Path, compiled_identifier: &str) -> io::Result<DistributionIdentity> {
    let directory = dokime_packaging::installation::directory(executable)?;
    let bytes = match fs::read(directory.join("distribution.json")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DistributionIdentity::new(compiled_identifier).map_err(io::Error::other);
        }
        Err(error) => return Err(error),
    };
    let identity: DistributionIdentity = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    identity.validate().map_err(io::Error::other)?;
    Ok(identity)
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod distribution_tests {
    use super::*;

    #[test]
    fn separate_roots() {
        for system in ["windows", "macos", "linux"] {
            let get = |key: &str| Some(PathBuf::from(if cfg!(windows) { "C:/user" } else { "/user" }).join(key));
            let plain = ApplicationPaths::resolve_with(DEFAULT_APPLICATION_ID, None, system, get).unwrap();
            let branded = ApplicationPaths::resolve_with("com.example.testhub", None, system, get).unwrap();
            for (plain, branded) in [
                (plain.root.clone(), branded.root.clone()),
                (plain.default_data(), branded.default_data()),
                (plain.plugins(), branded.plugins()),
                (plain.logs(), branded.logs()),
            ] {
                assert_ne!(plain, branded);
                assert!(branded.to_string_lossy().contains("com.example.testhub"));
            }
            let logs = match system {
                "windows" => get("LOCALAPPDATA").unwrap().join("com.example.testhub/logs"),
                "macos" => get("HOME").unwrap().join("Library/Logs/com.example.testhub"),
                _ => get("XDG_STATE_HOME").unwrap().join("com.example.testhub/logs"),
            };
            assert_eq!(branded.logs(), logs);
        }
    }

    #[test]
    fn unix_fallbacks() {
        let home = PathBuf::from(if cfg!(windows) { "C:/user" } else { "/user" });
        let get = |key: &str| if key == "HOME" { Some(home.clone()) } else { Some(PathBuf::from("relative")) };
        let paths = ApplicationPaths::resolve_with(DEFAULT_APPLICATION_ID, None, "linux", get).unwrap();
        assert_eq!(paths.root, home.join(".local/share").join(DEFAULT_APPLICATION_ID));
        assert_eq!(paths.logs(), home.join(".local/state").join(DEFAULT_APPLICATION_ID).join("logs"));
    }

    #[test]
    fn explicit_root() {
        let root = PathBuf::from(if cfg!(windows) { "C:/isolated" } else { "/isolated" });
        let paths = ApplicationPaths::resolve_with(DEFAULT_APPLICATION_ID, Some(root.clone()), env::consts::OS, |_| None).unwrap();
        assert_eq!(paths.root, root);
        assert_eq!(paths.logs(), root.join("logs"));
        assert_eq!(paths.plugins(), root.join("data/plugins"));
        assert!(ApplicationPaths::resolve_with(DEFAULT_APPLICATION_ID, None, env::consts::OS, |_| Some("relative".into())).is_err());
    }
}
