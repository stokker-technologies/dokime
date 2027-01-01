/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Read the Settings an Organization Enforces on Every User of a PC

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::io;
#[cfg(not(windows))]
use std::path::Path;
use std::sync::Arc;

// Third Party Imports
use dokime_packaging::organization::policy::Mode;
use harmos_runtime::grpc::middleware::{Enter, Invocation, Middleware};
use serde::Deserialize;

// Local Imports
use crate::{Error, Result};

/* === Constants === */

/// The Policy Key Group Policy and Intune Write, Under HKLM and HKCU.
pub const REGISTRY_KEY: &str = r"SOFTWARE\Policies\Stokker\Dokime";

/// The Machine Policy File on Linux, Writable Only by Root.
pub const POLICY_FILE: &str = "/etc/dokime/policy.toml";

pub const INSTALL_DISABLED: &str = "Your organization's policy turns off plugin installs";

const REMOTE_ACCESS: [&str; 2] = ["/dokime.host.v1.access.Listener/Set", "/dokime.host.v1.access.Pairings/Create"];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Settings IT Enforces for Every User of a PC. A Missing Value Leaves the User's Own Choice in Place.
///
/// On Windows these are registry values under [`REGISTRY_KEY`], read from HKLM before HKCU, so the
/// ADMX template in the release assets sets them through Group Policy or Intune. On Linux they come
/// from [`POLICY_FILE`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// `disabled`, `manual` or `automatic_check`.
    pub update_mode: Option<Mode>,

    /// An HTTPS update manifest that replaces every other update source.
    pub update_manifest: Option<String>,

    /// `false` keeps the remote access listener off and refuses new pairings.
    pub remote_access: Option<bool>,

    /// `false` refuses installing, upgrading and removing plugins.
    pub plugin_install: Option<bool>,

    /// `false` keeps usage statistics off; `true` still leaves the choice to the user.
    pub usage_statistics: Option<bool>,
}

struct Gate;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Policy {
    /// Read the Enforced Policy of This PC; an Unreadable Policy Is an Error, Never an Empty One.
    pub fn read() -> Result<Self> {
        let policy = Self::read_source().map_err(|error| Error::Invalid(format!("Read Organization Policy: {error}")))?;
        policy.validate()?;
        Ok(policy)
    }

    pub fn enforced() -> Self {
        Self::read().unwrap_or_else(Self::unreadable)
    }

    fn unreadable(error: Error) -> Self {
        tracing::error!(%error, "Organization policy is unreadable, applying the locked policy");
        Self::locked()
    }

    /// What Applies When the Policy Cannot Be Read: Updates Off, No Remote Access, No Plugin Changes, No Usage Statistics.
    pub fn locked() -> Self {
        Self {
            update_mode: Some(Mode::Disabled),
            update_manifest: None,
            remote_access: Some(false),
            plugin_install: Some(false),
            usage_statistics: Some(false),
        }
    }

    pub fn allows_usage_statistics(&self) -> bool {
        self.usage_statistics != Some(false)
    }

    pub fn allows_remote_access(&self) -> bool {
        self.remote_access != Some(false)
    }

    pub fn allows_plugin_install(&self) -> bool {
        self.plugin_install != Some(false)
    }

    pub fn require_plugin_install(&self) -> dokime_operations::Result<()> {
        self.allows_plugin_install().then_some(()).ok_or_else(|| dokime_operations::Error::Permission(INSTALL_DISABLED.into()))
    }

    fn validate(&self) -> Result<()> {
        if let Some(manifest) = &self.update_manifest {
            dokime_packaging::organization::policy::https_url(manifest)
                .map_err(|error| Error::Invalid(format!("Read Organization Policy: update_manifest: {error}")))?;
        }
        Ok(())
    }

    /// Plugin Changes Are Checked in the Operations Themselves, Including In-Process Calls.
    pub(crate) fn gate(&self) -> Option<Arc<dyn Middleware>> {
        (!self.allows_remote_access()).then(|| Arc::new(Gate) as Arc<dyn Middleware>)
    }

    #[cfg(windows)]
    fn read_source() -> io::Result<Self> {
        let mode = registry::string("UpdateMode")?
            .map(|value| serde_json::from_value(serde_json::Value::String(value)))
            .transpose()
            .map_err(|_| io::Error::other("UpdateMode must be disabled, manual or automatic_check"))?;
        Ok(Self {
            update_mode: mode,
            update_manifest: registry::string("UpdateManifest")?,
            remote_access: registry::flag("RemoteAccess")?,
            plugin_install: registry::flag("PluginInstall")?,
            usage_statistics: registry::flag("UsageStatistics")?,
        })
    }

    #[cfg(not(windows))]
    fn read_source() -> io::Result<Self> {
        Self::read_file(Path::new(POLICY_FILE))
    }

    #[cfg(not(windows))]
    fn read_file(path: &Path) -> io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|error| io::Error::other(format!("{}: {error}", path.display()))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }
}

impl Middleware for Gate {
    fn enter<'a>(&'a self, call: &'a mut Invocation) -> Enter<'a> {
        let refused = REMOTE_ACCESS.contains(&call.path());
        Box::pin(async move { if refused { Err(harmos_runtime::Error::PermissionDenied) } else { Ok(()) } })
    }
}

/* === Public Functions === */

/* === Private Functions === */

#[cfg(windows)]
mod registry {
    use std::io;
    use std::ptr;

    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
    };

    use super::REGISTRY_KEY;

    // Machine Policy Wins Over User Policy; Users Cannot Write Either Hive's Policies Key.
    const ROOTS: [HKEY; 2] = [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER];

    pub(super) fn string(name: &str) -> io::Result<Option<String>> {
        for root in ROOTS {
            if let Some(value) = read_string(root, name)? {
                return Ok(Some(value));
            }
        }
        Ok(None)
    }

    pub(super) fn flag(name: &str) -> io::Result<Option<bool>> {
        for root in ROOTS {
            if let Some(value) = read_dword(root, name)? {
                return Ok(Some(value != 0));
            }
        }
        Ok(None)
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(Some(0)).collect()
    }

    fn read_string(root: HKEY, name: &str) -> io::Result<Option<String>> {
        let (key, value) = (wide(REGISTRY_KEY), wide(name));
        let mut bytes = 0u32;
        // SAFETY: Both names are NUL-terminated UTF-16 and a null buffer asks only for the size.
        let status =
            unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, ptr::null_mut(), ptr::null_mut(), &mut bytes) };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let mut buffer = vec![0u16; (bytes as usize).div_ceil(2)];
        // SAFETY: The buffer holds `bytes` bytes, as the size query reported.
        let status = unsafe {
            RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, ptr::null_mut(), buffer.as_mut_ptr().cast(), &mut bytes)
        };
        if status != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        buffer.truncate((bytes as usize / 2).saturating_sub(1));
        String::from_utf16(&buffer).map(Some).map_err(|_| io::Error::other(format!("{name} is not valid text")))
    }

    fn read_dword(root: HKEY, name: &str) -> io::Result<Option<u32>> {
        let (key, value) = (wide(REGISTRY_KEY), wide(name));
        let mut data = 0u32;
        let mut bytes = size_of::<u32>() as u32;
        // SAFETY: Both names are NUL-terminated UTF-16 and `data` holds one DWORD.
        let status = unsafe {
            RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, ptr::null_mut(), (&raw mut data).cast(), &mut bytes)
        };
        match status {
            ERROR_SUCCESS => Ok(Some(data)),
            ERROR_FILE_NOT_FOUND => Ok(None),
            status => Err(io::Error::from_raw_os_error(status as i32)),
        }
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_refuses_only_what_policy_turns_off() {
        assert!(Policy::default().gate().is_none());
        let policy = Policy {
            plugin_install: Some(false),
            remote_access: Some(true),
            ..Default::default()
        };
        assert!(!policy.allows_plugin_install());
        assert!(policy.allows_remote_access());
        assert!(policy.gate().is_none());
        assert!(Policy::locked().gate().is_some());
        assert!(policy.allows_usage_statistics() && !Policy::locked().allows_usage_statistics());
        assert!(Policy::default().require_plugin_install().is_ok());
        assert_eq!(policy.require_plugin_install().unwrap_err().to_string(), INSTALL_DISABLED);
        let unreadable = Policy::unreadable(Error::Invalid("unreadable".into()));
        assert_eq!(unreadable.require_plugin_install().unwrap_err().to_string(), INSTALL_DISABLED);
    }

    #[test]
    fn update_manifest_must_be_https() {
        let policy = Policy {
            update_manifest: Some("http://updates.example.test/latest.json".into()),
            ..Default::default()
        };
        assert!(policy.validate().is_err());
    }

    #[cfg(not(windows))]
    #[test]
    fn linux_policy_file_is_optional_and_strict() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("policy.toml");
        assert_eq!(Policy::read_file(&path)?, Policy::default());
        std::fs::write(&path, "update_mode = \"disabled\"\nremote_access = false\nplugin_install = false\nusage_statistics = false\n")?;
        let policy = Policy::read_file(&path)?;
        assert_eq!(policy.update_mode, Some(Mode::Disabled));
        assert!(!policy.allows_remote_access() && !policy.allows_plugin_install() && !policy.allows_usage_statistics());
        std::fs::write(&path, "plugins = false\n")?;
        assert!(Policy::read_file(&path).is_err());
        Ok(())
    }
}
