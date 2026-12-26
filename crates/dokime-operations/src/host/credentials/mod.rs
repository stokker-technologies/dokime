/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Coordinate Credential Access Across Host Processes

/* === Modules === */

#[cfg(target_os = "windows")]
mod windows;

#[cfg(unix)]
mod unix;

/* === Re-Exports === */

#[cfg(target_os = "windows")]
pub(crate) use windows::call;

#[cfg(unix)]
pub(crate) use unix::call;

/* === Imports === */

// Standard Library Imports
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

// Third Party Imports
use zeroize::Zeroizing;

// Local Imports

/* === Constants === */

static FILE_ONLY: AtomicBool = AtomicBool::new(cfg!(test));

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Native Service Prefix or an Absolute Credential Folder.
///
/// One host configuration value, default [`CredentialNamespace::DEFAULT`]: a host only reads, writes and
/// removes credentials inside its own namespace, so hosts in different namespaces never share an entry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialNamespace(Option<String>);

/// Native entries serialize access because concurrent Windows calls can resurrect deleted entries.
pub struct Entry(Backend);

/// One Backend's Credentials: Each Name Is One Entry, Account `<backend-id>:<name>` in `<namespace>.vault`.
///
/// Names are fixed by what they hold (`secret:<identifier>`, `access:<revision>`), so a write replaces its entry in
/// place and the catalog in `settings.toml` names every entry the backend owns; no slot journal is needed.
#[derive(Clone, Debug)]
pub struct Vault {
    service: String,
    backend_id: String,
}

/* === Enums === */

enum Backend {
    Native(keyring::Entry),
    File(PathBuf),
}

/* === Traits === */

/* === Implementations === */

impl CredentialNamespace {
    /// The Namespace Every Released Host Has Used, So Existing Credentials Stay Readable.
    pub const DEFAULT: &str = "dokime";

    pub fn configured(namespace: Option<String>) -> Result<Self, String> {
        match std::env::var("DOKIME_CREDENTIAL_NAMESPACE") {
            Ok(value) => Self::new(value),
            Err(std::env::VarError::NotPresent) => namespace.map_or_else(|| Ok(Self::default()), Self::new),
            Err(std::env::VarError::NotUnicode(_)) => Err("Set DOKIME_CREDENTIAL_NAMESPACE to a Unicode value".into()),
        }
    }

    pub fn new(namespace: impl Into<String>) -> Result<Self, String> {
        let namespace = namespace.into();
        let native = !namespace.is_empty()
            && namespace.len() <= 64
            && namespace.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'));
        let file = namespace.strip_prefix("file:").is_some_and(|folder| Path::new(folder).is_absolute() && !folder.contains('\0'));
        if !native && !file {
            return Err(format!(
                "Configure the Credential Namespace: Use 1 to 64 ASCII Letters, Digits, Dots, Dashes or Underscores or file:<absolute folder>, Not {namespace:?}"
            ));
        }
        Ok(Self(Some(namespace)))
    }

    /// Resolve the implicit namespace only once the host knows its actual data folder.
    pub fn resolve(&self, root: &Path, default: impl FnOnce() -> Option<PathBuf>, development: bool) -> Result<Self, String> {
        if self.0.is_some() || !development {
            return Ok(self.clone());
        }
        let root = std::path::absolute(root).map_err(|error| format!("Resolve Credential Folder: {error}"))?;
        if default().as_ref() == Some(&root) {
            return Ok(self.clone());
        }
        let folder = root.join(dokime_storage::CREDENTIALS);
        let path = folder.to_str().ok_or("Resolve Credential Folder: Use a Unicode Path")?;
        Self::new(format!("file:{path}"))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_deref().unwrap_or(Self::DEFAULT)
    }
    pub fn folder(&self) -> Option<&Path> {
        self.as_str().strip_prefix("file:").map(Path::new)
    }

    pub fn service(&self, owner: &str) -> String {
        match self.folder() {
            Some(folder) => format!("file:{}", folder.join(owner).display()),
            None => format!("{}.{owner}", self.as_str()),
        }
    }
}

impl Vault {
    pub fn new(namespace: &CredentialNamespace, backend_id: &str) -> Self {
        Self {
            service: namespace.service("vault"),
            backend_id: backend_id.to_owned(),
        }
    }

    pub fn get(&self, name: &str) -> keyring::Result<Zeroizing<String>> {
        self.entry(name)?.get_password().map(Zeroizing::new)
    }

    /// Writes the Value and Reads It Back, So a Write the Native Store Dropped Is Refused.
    pub fn set(&self, name: &str, value: &str) -> keyring::Result<()> {
        let entry = self.entry(name)?;
        entry.set_password(value)?;
        if entry.get_password().map(Zeroizing::new)?.as_str() != value {
            return Err(keyring::Error::PlatformFailure(Box::new(io::Error::other(
                "Save Credential: The Credential Store Returned Another Value",
            ))));
        }
        Ok(())
    }

    /// Removes the Entry; a Missing Entry Is Already Removed.
    pub fn delete(&self, name: &str) -> keyring::Result<()> {
        match self.entry(name)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error),
        }
    }

    fn entry(&self, name: &str) -> keyring::Result<Entry> {
        Entry::new(&self.service, &format!("{}:{name}", self.backend_id))
    }
}

impl Entry {
    pub fn new(service: &str, account: &str) -> keyring::Result<Self> {
        if let Some(folder) = service.strip_prefix("file:") {
            // Escape uppercase too, so case-insensitive filesystems keep distinct accounts.
            let mut name = String::from("_");
            for byte in account.bytes() {
                match byte {
                    b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => name.push(byte as char),
                    _ => name.push_str(&format!("%{byte:02x}")),
                }
            }
            return Ok(Self(Backend::File(Path::new(folder).join(name))));
        }
        if FILE_ONLY.load(Ordering::Relaxed) {
            return Err(keyring::Error::PlatformFailure(Box::new(io::Error::other("Open Test Credential: Use a file: namespace"))));
        }
        keyring::Entry::new(service, account).map(|entry| Self(Backend::Native(entry)))
    }

    pub fn get_password(&self) -> keyring::Result<String> {
        match &self.0 {
            Backend::Native(inner) => call(inner, |entry| entry.get_password()),
            Backend::File(path) => fs::read_to_string(path).map_err(|error| file_error(path, "Read", error)),
        }
    }

    pub fn get_secret(&self) -> keyring::Result<Vec<u8>> {
        match &self.0 {
            Backend::Native(inner) => call(inner, |entry| entry.get_secret()),
            Backend::File(path) => fs::read(path).map_err(|error| file_error(path, "Read", error)),
        }
    }

    pub fn set_password(&self, value: &str) -> keyring::Result<()> {
        match &self.0 {
            Backend::Native(inner) => call(inner, |entry| entry.set_password(value)),
            Backend::File(path) => {
                let folder = path.parent().unwrap();
                let save = || -> io::Result<()> {
                    fs::create_dir_all(folder)?;
                    let mut file = tempfile::NamedTempFile::new_in(folder)?;
                    file.write_all(value.as_bytes())?;
                    file.persist(path)?;
                    Ok(())
                };
                save().map_err(|error| failure(path, "Save", error))
            }
        }
    }

    pub fn delete_credential(&self) -> keyring::Result<()> {
        match &self.0 {
            Backend::File(path) => fs::remove_file(path).map_err(|error| file_error(path, "Remove", error)),
            Backend::Native(inner) => call(inner, |entry| {
                entry.delete_credential()?;
                match entry.get_secret().map(Zeroizing::new) {
                    Err(keyring::Error::NoEntry) => Ok(()),
                    Err(error) => Err(error),
                    Ok(_) => Err(keyring::Error::PlatformFailure(Box::new(io::Error::other(
                        "Remove Native Credential: Stop Other Credential Writers and Retry Removing This Root",
                    )))),
                }
            }),
        }
    }
}

/* === Public Functions === */

/// Disable Native Credentials for the Lifetime of This Test Process.
pub fn require_file_credentials() {
    FILE_ONLY.store(true, Ordering::Relaxed);
}

/* === Private Functions === */

fn file_error(path: &Path, action: &str, error: io::Error) -> keyring::Error {
    if error.kind() == io::ErrorKind::NotFound {
        return keyring::Error::NoEntry;
    }
    failure(path, action, error)
}

fn failure(path: &Path, action: &str, error: io::Error) -> keyring::Error {
    keyring::Error::PlatformFailure(Box::new(io::Error::other(format!("{action} Credential at {}: {error}", path.display()))))
}

/* === Tests === */

#[test]
fn host_namespace_follows_the_data_folder_only_in_development() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let default = root.path().join("default");
    let other = root.path().join("other");
    let installed = || Some(default.clone());
    let implicit = CredentialNamespace::default();
    for name in ["dokime", "custom"] {
        let explicit = CredentialNamespace::new(name)?;
        assert_eq!(explicit.resolve(&other, installed, true)?, explicit);
    }
    assert_eq!(implicit.resolve(&default, installed, true)?, implicit);
    assert_eq!(implicit.resolve(&other, installed, false)?, implicit);
    let local = implicit.resolve(&other, installed, true)?;
    assert_eq!(local.folder(), Some(other.join("credentials").as_path()));
    Ok(())
}

#[test]
fn file_entries_replace_and_remove_independently() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let service = CredentialNamespace::new(format!("file:{}", root.path().display()))?.service("vault");
    let first = Entry::new(&service, "a:b")?;
    let second = Entry::new(&service, "a%3ab")?;
    first.set_password("one")?;
    second.set_password("two")?;
    assert_eq!(first.get_password()?, "one");
    first.set_password("three")?;
    assert_eq!(first.get_secret()?, b"three");
    first.delete_credential()?;
    assert!(matches!(first.get_password(), Err(keyring::Error::NoEntry)));
    assert_eq!(second.get_password()?, "two");
    Ok(())
}
