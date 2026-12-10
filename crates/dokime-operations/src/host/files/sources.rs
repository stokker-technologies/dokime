/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Source Access Shared by Captures and Follows: Plugin Secrets, Refusals and Artifact Names

/* === Modules === */

/* === Re-Exports === */

pub(crate) use harmos_runtime::storage::sources::{Change, Chunk, Cursor, Source, SourceFile, Sources};

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeSet;
use std::error::Error as _;
use std::sync::Arc;

// Third Party Imports
use harmos_runtime::storage::sources::{Credential, Credentials};
use harmos_runtime::storage::{self, BackendFailure, StorageFuture};

// Local Imports
use crate::native::Binding;
use crate::{Error, Result};
use dokime_protocol::model::CaptureGapReason;

/* === Constants === */

const RESOLVE: &str = "Resolve Source Secret";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Listing Bounded to the Host's Capture File Limit for Continuous Reads.
pub(crate) struct Listing {
    pub files: Vec<SourceFile>,
    /// Older Files Left Out to Stay Within the Limit; They Left the Selection, They Did Not Vanish.
    pub left: BTreeSet<String>,
}

/// Resolves a Source Secret as the Calling Plugin's Declared Secret, Exactly as `Secrets.Get` Does.
pub struct PluginSecrets(pub Arc<Binding>);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Credentials for PluginSecrets {
    fn resolve<'a>(&'a self, plugin: &'a str, secret: &'a str) -> StorageFuture<'a, Credential> {
        Box::pin(async move {
            let refused = |error: Error| storage::Error::backend("source secret", BackendFailure::Permanent, error);
            let context = self.0.context().ok_or_else(|| refused(Error::Unavailable(format!("{RESOLVE}: Assemble the Host Context"))))?;
            let (value, _) = crate::host::secrets::get::declared(&context, plugin, secret, RESOLVE).await.map_err(refused)?;
            // A PEM Block Is an SSH Private Key; Anything Else Is a Password.
            Ok(if value.starts_with("-----BEGIN") { Credential::PrivateKey(value) } else { Credential::Password(value) })
        })
    }
}

/* === Public Functions === */

/// Keeps the `maximum` Most Recently Modified Files, So a Source That Keeps Rotating Files Never Outgrows a Continuous Read.
pub(crate) fn newest(mut files: Vec<SourceFile>, maximum: usize) -> Listing {
    if files.len() <= maximum {
        return Listing { files, left: BTreeSet::new() };
    }
    let modified = |file: &SourceFile| file.modified.as_ref().map(|at| (at.seconds, at.nanos));
    files.sort_by(|a, b| modified(b).cmp(&modified(a)).then_with(|| b.path.cmp(&a.path)));
    let left = files.split_off(maximum).into_iter().map(|file| file.path).collect();
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Listing { files, left }
}

/// A Source Refusal Naming the Action: Transient Failures Are Retryable, Anything Else Corrects the Source.
pub(crate) fn failure(action: &str, error: storage::Error) -> Error {
    let mut message = format!("{action}: {error}");
    let mut cause = error.source();
    while let Some(source) = cause {
        let text = source.to_string();
        if !message.contains(&text) {
            message.push_str(": ");
            message.push_str(&text);
        }
        cause = source.source();
    }
    match error.backend_failure() {
        Some(BackendFailure::Transient) | None => Error::Unavailable(message),
        Some(_) => Error::Invalid(message),
    }
}

/// The Selected Source; Requests Must Carry One.
pub(crate) fn source(action: &str, source: Option<Source>) -> Result<Source> {
    let source = source.filter(|source| source.location.is_some());
    source.ok_or_else(|| {
        Error::Invalid(format!(
            "{action}: Select a Source With Source.plugin, Source.host or Source.ftp; Source.ssh Needs a Host Built With the Library's `ssh` Feature, Which Dokime Builds Do Not Enable for Now"
        ))
    })
}

/// A Single-File Source Names Its Artifact With the Whole Output; a Selection Puts Each File Below It.
pub(crate) fn validate_output(action: &str, output: &str, single: bool) -> Result<()> {
    if output.is_empty() && !single {
        return Ok(());
    }
    if !relative(output) {
        return Err(Error::Invalid(format!("{action}: Name the Output as a Relative Forward-Slash Path Without Traversal")));
    }
    Ok(())
}

/// The Artifact Holding a Source File: `<output>/<path>`, or `<output>` for a Single File.
///
/// Listed paths come from plugins and remote servers, so a path that could leave the output is refused.
pub(crate) fn artifact_name(action: &str, output: &str, path: &str) -> Result<String> {
    if path.is_empty() {
        return Ok(output.to_owned());
    }
    if !relative(path) {
        return Err(Error::Invalid(format!("{action}: List Source Files as Relative Forward-Slash Paths Without Traversal")));
    }
    Ok(if output.is_empty() { path.to_owned() } else { format!("{output}/{path}") })
}

pub(crate) fn reason(change: Change) -> CaptureGapReason {
    match change {
        Change::Truncated => CaptureGapReason::Truncated,
        Change::Replaced => CaptureGapReason::Replaced,
        Change::Vanished => CaptureGapReason::Vanished,
    }
}

pub(crate) fn media_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).as_deref() {
        Some("log" | "txt") => "text/plain",
        Some("csv") => "text/csv",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

/* === Private Functions === */

fn relative(path: &str) -> bool {
    !path.contains(['\\', ':']) && path.split('/').all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{artifact_name, validate_output};

    #[test]
    fn artifact_names_stay_relative_and_within_the_output() {
        assert!(validate_output("Capture", "", false).is_ok());
        assert!(validate_output("Capture", "device/logs", true).is_ok());
        assert!(validate_output("Capture", "", true).is_err());
        assert_eq!(artifact_name("Capture", "device", "").unwrap(), "device");
        assert_eq!(artifact_name("Capture", "device", "a/b.log").unwrap(), "device/a/b.log");
        assert_eq!(artifact_name("Capture", "", "b.log").unwrap(), "b.log");
        for invalid in ["/absolute", "a/../b", "a//b", "c:\\device", "./device"] {
            assert!(validate_output("Capture", invalid, false).is_err(), "{invalid}");
            assert!(artifact_name("Capture", "device", invalid).is_err(), "{invalid}");
        }
    }
}
