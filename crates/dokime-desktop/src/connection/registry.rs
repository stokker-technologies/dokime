/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Backend Registry Commands

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::host::Pairing;
use super::{ConnectionError, ConnectionSnapshot};
use crate::native_session::{BackendSelection, DesktopSession};
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Default)]
pub struct Registry {
    serial: tokio::sync::Mutex<()>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub profiles: Vec<Profile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub identifier: String,
    pub label: String,
    pub endpoint: String,
    pub endpoints: Vec<String>,
    pub expected_backend_id: Option<String>,
    pub certificate_pem: Option<String>,
    pub pairing_file: String,
}

struct Store {
    path: PathBuf,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    fn discover(override_path: Option<&Path>) -> io::Result<Self> {
        if let Some(path) = override_path {
            return Ok(Self { path: path.to_path_buf() });
        }
        let environment = |key: &str| std::env::var_os(key).filter(|value| !value.is_empty()).map(PathBuf::from);
        let base = if cfg!(target_os = "windows") {
            environment("APPDATA")
        } else if cfg!(target_os = "macos") {
            environment("HOME").map(|home| home.join("Library/Application Support"))
        } else {
            environment("XDG_CONFIG_HOME").or_else(|| environment("HOME").map(|home| home.join(".config")))
        }
        .ok_or_else(|| io::Error::other("Read Saved Backends: Configure an Application Data Directory"))?;
        Ok(Self { path: base.join("dokime/remotes") })
    }

    fn load(&self) -> io::Result<Document> {
        let entries = match std::fs::read_dir(&self.path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Document::default()),
            Err(error) => return Err(error),
        };
        let mut profiles = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("pair") {
                continue;
            }
            let pairing = super::host::pairing::read(&path).map_err(io::Error::other)?;
            let identifier = path
                .file_stem()
                .and_then(|name| name.to_str())
                .ok_or_else(|| io::Error::other("Read Saved Backends: Pairing Filename Must Be UTF-8"))?;
            profiles.push(profile(&pairing, identifier, &path)?);
        }
        profiles.sort_by(|left, right| left.identifier.cmp(&right.identifier));
        Ok(Document { profiles })
    }

    fn import_pairing(&self, pairing: &Pairing, identifier: &str) -> io::Result<Profile> {
        validate_identifier(identifier)?;
        super::host::pairing::validate(pairing).map_err(io::Error::other)?;
        harmos_runtime::filesystem::publication::create_dir_all(&self.path).map_err(io::Error::other)?;
        restrict_to_owner(&self.path, 0o700).map_err(io::Error::other)?;
        let destination = self.path.join(format!("{identifier}.pair"));
        let bytes = pairing.to_bytes().map_err(io::Error::other)?;
        create_private(&destination, &bytes)?;
        profile(pairing, identifier, &destination)
    }

    fn remove(&self, identifier: &str) -> io::Result<()> {
        validate_identifier(identifier)?;
        std::fs::remove_file(self.path.join(format!("{identifier}.pair")))
    }
}

/* === Public Functions === */

pub async fn load() -> Result<Document, ConnectionError> {
    tokio::task::spawn_blocking(|| Store::discover(None).and_then(|store| store.load()).map_err(persistence))
        .await
        .map_err(|error| ConnectionError::BackendUnavailable { cause: error.to_string() })?
}

pub async fn import_path(
    owner: &DesktopSession, registry: &Registry, path: PathBuf, identifier: Option<String>,
) -> Result<Document, ConnectionError> {
    let identifier = {
        let _serial = registry.serial.lock().await;
        tokio::task::spawn_blocking(move || {
            let pairing = super::host::pairing::read(&path).map_err(persistence)?;
            let identifier = identifier.as_deref().unwrap_or(&pairing.backend_identifier);
            let store = Store::discover(None).map_err(persistence)?;
            store.import_pairing(&pairing, identifier).map_err(persistence)?;
            Ok::<_, ConnectionError>(identifier.to_owned())
        })
        .await
        .map_err(|error| ConnectionError::BackendUnavailable { cause: error.to_string() })??
    };
    owner.select(BackendSelection::Profile { identifier }).await.map_err(session_error)?;
    load().await
}

pub async fn desktop_backend_remove(registry: &Registry, owner: &DesktopSession, identifier: String) -> Result<Document, ConnectionError> {
    let _serial = registry.serial.lock().await;
    let removed_identifier = identifier.clone();
    let document = tokio::task::spawn_blocking(move || {
        let store = Store::discover(None).map_err(persistence)?;
        store.remove(&identifier).map_err(persistence)?;
        store.load().map_err(persistence)
    })
    .await
    .map_err(|error| ConnectionError::BackendUnavailable { cause: error.to_string() })??;
    owner.remove_profile(&removed_identifier).map_err(session_error)?;
    Ok(document)
}

pub async fn desktop_backend_use(
    registry: &Registry, owner: &DesktopSession, identifier: String,
) -> Result<ConnectionSnapshot, ConnectionError> {
    let _serial = registry.serial.lock().await;
    Ok(owner.select(BackendSelection::Profile { identifier }).await.map_err(session_error)?.connection)
}

pub fn session_error(error: crate::native_session::DesktopSessionError) -> ConnectionError {
    use crate::native_session::DesktopSessionError;
    let cause = match error {
        DesktopSessionError::Connection { error } => return error,
        DesktopSessionError::Archived { error, .. } => return session_error(*error),
        DesktopSessionError::Superseded => return ConnectionError::Superseded,
        DesktopSessionError::LocalBackendUnavailable => "This Desktop Attaches to a Backend Another Process Started".into(),
        DesktopSessionError::ShuttingDown => "The Desktop Is Shutting Down".into(),
        DesktopSessionError::BackendRunning { message, .. }
        | DesktopSessionError::Startup { message, .. }
        | DesktopSessionError::Shutdown { message }
        | DesktopSessionError::StorageReset { message, .. } => message,
    };
    ConnectionError::BackendUnavailable { cause }
}

/// Creates a file only its owner can read, never replacing one that exists.
pub(crate) fn create_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let folder = path.parent().ok_or_else(|| io::Error::other("Create a Private File: Its Folder Is Missing"))?;
    let mut staged = tempfile::NamedTempFile::new_in(folder)?;
    restrict_to_owner(staged.path(), 0o600).map_err(io::Error::other)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged.persist_noclobber(path)?;
    Ok(())
}

/* === Private Functions === */

#[cfg(unix)]
fn restrict_to_owner(path: &Path, mode: u32) -> Result<(), String> {
    use std::{fs, os::unix::fs::PermissionsExt};
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn restrict_to_owner(path: &Path, mode: u32) -> Result<(), String> {
    use std::{os::windows::ffi::OsStrExt, ptr::null_mut};
    use windows::{
        Win32::{
            Foundation::{HLOCAL, LocalFree},
            Security::{
                Authorization::{
                    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1, SE_FILE_OBJECT, SetNamedSecurityInfoW,
                },
                DACL_SECURITY_INFORMATION, GetSecurityDescriptorDacl, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
            },
        },
        core::{BOOL, PCWSTR},
    };
    let rule = if mode == 0o700 { "D:P(A;OICI;FA;;;OW)" } else { "D:P(A;;FA;;;OW)" };
    let rule: Vec<u16> = rule.encode_utf16().chain(Some(0)).collect();
    let path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // The Descriptor Owns The ACL Until SetNamedSecurityInfo Has Copied It.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(rule.as_ptr()), SDDL_REVISION_1, &mut descriptor, None)
            .map_err(|error| error.to_string())?;
        let result = (|| {
            let mut present = BOOL::default();
            let mut defaulted = BOOL::default();
            let mut acl = null_mut();
            GetSecurityDescriptorDacl(descriptor, &mut present, &mut acl, &mut defaulted).map_err(|error| error.to_string())?;
            if !present.as_bool() || acl.is_null() {
                return Err("Private file ACL is absent".into());
            }
            SetNamedSecurityInfoW(
                PCWSTR(path.as_ptr()),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                None,
                None,
                Some(acl),
                None,
            )
            .ok()
            .map_err(|error| error.to_string())
        })();
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        result
    }
}

#[cfg(not(any(unix, windows)))]
fn restrict_to_owner(_path: &Path, _mode: u32) -> Result<(), String> {
    Err("Private file permissions are unavailable on this platform".into())
}

fn persistence(error: impl std::error::Error) -> ConnectionError {
    let mut messages = Vec::new();
    let mut source = error.source();
    while let Some(error) = source {
        messages.push(error.to_string());
        source = error.source();
    }
    let mut cause = None;
    for message in messages.into_iter().rev() {
        cause = Some(Box::new(super::contract::RegistryCause { message, cause }));
    }
    ConnectionError::Registry { message: error.to_string(), cause }
}

pub(crate) fn get<'a>(document: &'a Document, identifier: &str) -> io::Result<&'a Profile> {
    validate_identifier(identifier)?;
    document
        .profiles
        .iter()
        .find(|profile| profile.identifier == identifier)
        .ok_or_else(|| io::Error::other("Connect Saved Backend: Import Its Pairing File Again"))
}

fn profile(pairing: &Pairing, identifier: &str, path: &Path) -> io::Result<Profile> {
    validate_identifier(identifier)?;
    Ok(Profile {
        identifier: identifier.to_owned(),
        label: pairing.label.clone(),
        endpoint: pairing.endpoints[0].clone(),
        endpoints: pairing.endpoints.clone(),
        expected_backend_id: Some(pairing.backend_identifier.clone()),
        certificate_pem: pairing.certificate_pem.clone(),
        pairing_file: std::path::absolute(path)?
            .to_str()
            .ok_or_else(|| io::Error::other("Read Saved Backend: Pairing Path Must Be UTF-8"))?
            .to_owned(),
    })
}

fn validate_identifier(identifier: &str) -> io::Result<()> {
    if identifier.is_empty()
        || identifier.len() > 256
        || matches!(identifier, "." | "..")
        || !identifier.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(io::Error::other("Save Backend: Use ASCII Letters, Digits, Dots, Underscores or Hyphens for the Identifier"));
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_inventory_preserves_files_and_excludes_credentials() -> Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let store = Store::discover(Some(root.path()))?;
        let certificate = rcgen::generate_simple_self_signed(vec!["localhost".into()])?;
        let pairing = Pairing {
            version: 1,
            backend_identifier: "host-identity".into(),
            label: "Remote Fixture".into(),
            endpoints: vec!["https://localhost:7443".into()],
            certificate_pem: Some(certificate.cert.pem()),
            access_key: Some("fixture-private-access-key-for-the-lab".into()),
        };
        let installed = store.import_pairing(&pairing, "lab")?;
        let original = std::fs::read(&installed.pairing_file)?;
        let inventory = store.load()?;
        assert_eq!(inventory.profiles.len(), 1);
        assert_eq!(get(&inventory, "lab")?.expected_backend_id.as_deref(), Some("host-identity"));
        assert!(!serde_json::to_string(&inventory)?.contains("fixture-private-access-key"));
        assert!(store.import_pairing(&pairing, "lab").is_err());
        assert_eq!(std::fs::read(&installed.pairing_file)?, original);
        assert!(store.import_pairing(&pairing, "../escape").is_err());
        assert!(store.remove("../escape").is_err());
        store.remove("lab")?;
        assert!(store.load()?.profiles.is_empty());
        Ok(())
    }

    #[test]
    fn a_private_file_is_readable_by_its_owner_alone_and_never_replaced() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("private");
        create_private(&path, b"first").unwrap();
        assert!(create_private(&path, b"second").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        #[cfg(windows)]
        {
            // One Full-Access Entry, Not Inherited From the Folder
            let listing = dokime_runtime::process::command("icacls").arg(&path).output().unwrap();
            let listing = String::from_utf8_lossy(&listing.stdout).into_owned();
            assert_eq!((listing.matches(":(").count(), listing.contains("(I)")), (1, false), "{listing}");
        }
    }
}
