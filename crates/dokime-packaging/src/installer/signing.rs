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

/* === Imports === */

// Standard Library Imports
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

// Third Party Imports
use base64::{Engine, engine::general_purpose::STANDARD};
use tauri_bundler::CustomSignCommandSettings;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

// Local Imports
use super::Error;
use super::{distribution::Distribution, manifest::Manifest};

/* === Constants === */

// Any of These Turns Azure Artifact Signing On; the Script Refuses an Incomplete Set.
const CREDENTIALS: [&str; 3] = ["AZURE_SIGNING_ENDPOINT", "AZURE_SIGNING_ACCOUNT", "AZURE_SIGNING_PROFILE"];
const RECORD: &str = "signed.txt";
// The Bundler Starts Its Signing Command Without a Way to Set the Record's Variable.
const SIGN: &str = "$ErrorActionPreference = 'Stop'\n$env:SIGNING_RECORD = Join-Path $PSScriptRoot 'signed.txt'\n& (Join-Path $PSScriptRoot 'authenticode.ps1') @args\nexit $LASTEXITCODE\n";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Staged Script That Signs and Checks Windows Files With Azure Artifact Signing.
pub(super) struct Authenticode {
    folder: PathBuf,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Authenticode {
    pub(super) fn stage(scratch: &Path) -> Result<Self, Error> {
        let folder = scratch.join("signing");
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("authenticode.ps1"), include_str!("../../../../tools/powershell/authenticode.ps1"))?;
        fs::write(folder.join("sign.ps1"), SIGN)?;
        Ok(Self { folder })
    }

    /// The Command With Which the Bundler Signs the NSIS Plugins, the Uninstaller and the Installer.
    pub(super) fn command(&self) -> CustomSignCommandSettings {
        let script = self.folder.join("sign.ps1").to_string_lossy().into_owned();
        CustomSignCommandSettings {
            cmd: "pwsh".into(),
            args: vec!["-NoProfile".into(), "-NonInteractive".into(), "-File".into(), script, "%1".into()],
        }
    }

    pub(super) fn sign(&self, path: &Path, tools: fn(&OsStr) -> Command) -> Result<(), Error> {
        let mut command = tools(OsStr::new("pwsh"));
        command.args(["-NoProfile", "-NonInteractive", "-File"]).arg(self.folder.join("sign.ps1")).arg(path).stdin(Stdio::null());
        // The Script's Own Message Names the Missing Credential or the Refused File.
        let output = command.output().map_err(|_| Error::Invalid("Authenticode signing requires PowerShell 7".into()))?;
        if !output.status.success() {
            let reason = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            return Err(Error::Invalid(format!("Authenticode signing failed for {}: {reason}", path.display())));
        }
        Ok(())
    }

    /// NSIS Ignores a Failure to Sign the Uninstaller, Which It Builds as a Temporary File.
    pub(super) fn verify_uninstaller(&self) -> Result<(), Error> {
        let record = fs::read_to_string(self.folder.join(RECORD)).unwrap_or_default();
        if !record.lines().any(|path| path.trim_end().ends_with(".tmp")) {
            return Err(Error::Invalid("Authenticode signing left the uninstaller unsigned".into()));
        }
        Ok(())
    }
}

/* === Public Functions === */

pub(super) fn authenticode_enabled() -> bool {
    configured(|name| env::var_os(name))
}

pub fn updater(
    manifest: &Manifest, distribution: &Distribution, package: &Path, output: &Path, tools: fn(&OsStr) -> Command,
) -> Result<(), Error> {
    let Some(settings) = manifest.signing.as_ref().and_then(|s| s.updater.as_ref()) else {
        return Ok(());
    };
    let scratch = tempfile::tempdir()?;
    let key = scratch.path().join("updater.key");
    let mut sources = 0;
    let mut material = None;
    if let Some(path) = &settings.private_key_file {
        sources += 1;
        material = Some(fs::read(path)?);
    }
    if let Some(name) = &settings.private_key_path_env {
        sources += 1;
        let path = env::var_os(name).ok_or_else(|| Error::Invalid("updater key path environment is missing".into()))?;
        material = Some(fs::read(path)?);
    }
    if let Some(name) = &settings.private_key_env {
        sources += 1;
        let value = env::var(name).map_err(|_| Error::Invalid("updater private key environment is missing".into()))?;
        material = Some(if Path::new(&value).is_file() { fs::read(&value)? } else { value.into_bytes() });
    }
    if sources != 1 {
        return Err(Error::Invalid("updater signing requires exactly one private key file/environment reference".into()));
    }
    let material = material.ok_or_else(|| Error::Invalid("updater key is missing".into()))?;
    let material = if material.starts_with(b"untrusted comment:") {
        material
    } else {
        STANDARD
            .decode(material.iter().copied().filter(|byte| !byte.is_ascii_whitespace()).collect::<Vec<_>>())
            .map_err(|_| Error::Invalid("updater key file must contain a minisign secret key or its base64 encoding".into()))?
    };
    fs::write(&key, material)?;
    let signature = scratch.path().join("installer.minisig");
    let password = env::var(&settings.password_env).map_err(|_| Error::Invalid("updater password environment is missing".into()))?;
    let filename =
        package.file_name().and_then(|name| name.to_str()).ok_or_else(|| Error::Invalid("Use a UTF-8 Installer Filename".into()))?;
    let trusted_comment = format!("file:{filename}\tversion:{}", manifest.installer.version);
    let mut child = tools(OsStr::new("minisign"))
        .args(["-S", "-q", "-s"])
        .arg(&key)
        .arg("-m")
        .arg(package)
        .arg("-x")
        .arg(&signature)
        .arg("-t")
        .arg(trusted_comment)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| Error::Invalid("updater signing requires minisign".into()))?;
    let mut input = child.stdin.take().ok_or_else(|| Error::Invalid("updater signing input unavailable".into()))?;
    input.write_all(password.as_bytes())?;
    input.write_all(b"\n")?;
    drop(input);
    if !child.wait()?.success() {
        return Err(Error::Invalid("updater signing failed".into()));
    }
    let public_key = scratch.path().join("updater.pub");
    fs::write(
        &public_key,
        STANDARD
            .decode(distribution.identity.updater_public_key.trim())
            .map_err(|_| Error::Invalid("compiled updater public key is invalid".into()))?,
    )?;
    run(
        tools(OsStr::new("minisign")).args(["-V", "-q", "-m"]).arg(package).arg("-p").arg(&public_key).arg("-x").arg(&signature),
        "updater signature does not match compiled application trust",
    )?;
    let signature = STANDARD.encode(fs::read(signature)?);
    fs::write(package.with_extension("exe.sig"), format!("{signature}\n"))?;
    let published = OffsetDateTime::now_utc().format(&Rfc3339).map_err(|e| Error::Invalid(e.to_string()))?;
    let url = format!("{}/{}", settings.base_url()?.trim_end_matches('/'), filename);
    let metadata = serde_json::json!({
        "version":manifest.installer.version,
        "pub_date":published,
        "platforms":{
            "windows-x86_64-setup":{
                "signature":signature,
                "url":url,
            },
        },
    });
    fs::write(output.join("latest.json"), serde_json::to_vec_pretty(&metadata)?)?;
    scratch.close()?;
    Ok(())
}

pub(crate) fn run(command: &mut Command, requirement: &str) -> Result<(), Error> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| Error::Invalid(requirement.into()))?;
    if !status.success() {
        return Err(Error::Invalid(format!("{requirement}; tool failed with {status}")));
    }
    Ok(())
}

pub(crate) fn verify_rpm_signature(package: &Path, tools: fn(&OsStr) -> Command) -> Result<(), Error> {
    let result = tools(OsStr::new("rpmkeys"))
        .arg("--checksig")
        .arg(package)
        .env("LC_ALL", "C")
        .output()
        .map_err(|_| Error::Invalid("RPM signature verification requires rpmkeys".into()))?;
    let output = String::from_utf8_lossy(&result.stdout).to_ascii_lowercase();
    if !result.status.success() || !output.contains("signatures ok") {
        return Err(Error::Invalid("RPM has no trusted valid signature".into()));
    }
    Ok(())
}

/* === Private Functions === */

fn configured(value: impl Fn(&str) -> Option<OsString>) -> bool {
    CREDENTIALS.iter().any(|name| value(name).is_some_and(|value| !value.is_empty()))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_signing_credential_turns_authenticode_on() {
        assert!(!configured(|_| None));
        assert!(!configured(|_| Some(OsString::new())));
        assert!(configured(|name| (name == "AZURE_SIGNING_PROFILE").then(|| "profile".into())));
    }

    #[test]
    fn only_a_recorded_uninstaller_counts_as_signed() -> Result<(), Error> {
        let folder = tempfile::tempdir()?;
        let authenticode = Authenticode::stage(folder.path())?;
        assert!(authenticode.verify_uninstaller().is_err());
        let record = authenticode.folder.join(RECORD);
        fs::write(&record, "C:\\kit\\dokime.exe\n")?;
        assert!(authenticode.verify_uninstaller().is_err());
        fs::write(&record, "C:\\kit\\dokime.exe\r\nC:\\Temp\\nst1A2B.tmp\r\n")?;
        authenticode.verify_uninstaller()
    }
}
