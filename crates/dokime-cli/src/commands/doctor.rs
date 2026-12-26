/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Diagnose Storage Without Changing Existing Roots

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    io::{Read, Write},
    path::PathBuf,
};

// Third Party Imports

// Local Imports
use crate::Result;
use crate::settings::Settings;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct StorageArgs {
    #[arg(long, help = "Storage Root to Check; Defaults to the Configured Root")]
    storage: Option<PathBuf>,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/* === Enums === */

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Check That a Storage Root Opens and Is Writable.
    Storage(StorageArgs),
}

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(command: Command, settings: Settings) -> Result<()> {
    let Command::Storage(args) = command;
    let root = args.storage.or(settings.storage.clone());
    let scratch = tempfile::Builder::new().prefix("dokime-doctor-").tempdir()?;
    let mut report = serde_json::json!({"scratch": true, "existing_root": root, "checks": [], "compatible": true});
    let result: crate::Result<()> = async {
        // Exercise Publication and Readback Only in Disposable Storage
        let mut file = tempfile::NamedTempFile::new_in(scratch.path())?;
        let probe = b"dokime storage probe";
        file.write_all(probe)?;
        file.as_file().sync_all()?;
        let path = scratch.path().join("probe");
        file.persist_noclobber(&path)?;
        let bytes = std::fs::read(&path)?;
        if bytes != probe {
            return Err("Scratch Readback Differs From Written Bytes".into());
        }
        std::fs::remove_file(&path)?;
        report["checks"].as_array_mut().unwrap().push("write_sync_rename_read_remove".into());

        // Validate a Frozen Copy; Never Open an Existing Database for Writing
        let copy = scratch.path().join("storage");
        std::fs::create_dir(&copy)?;
        let mut lease = None;
        if let Some(root) = &root {
            if !root.is_dir() {
                return Err("Select an Existing Storage Directory".into());
            }
            let entries = std::fs::read_dir(root)?.collect::<std::io::Result<Vec<_>>>()?;
            if !entries.is_empty() {
                let lock = std::fs::OpenOptions::new().read(true).write(true).open(root.join("local.lock"))?;
                lock.try_lock().map_err(|error| format!("Stop the Host Before Diagnosing Its Root: {error}"))?;
                lease = Some(lock);
                let layout = dokime_runtime::layout::EVIDENCE;
                let database = std::path::Path::new(layout).join(dokime_runtime::layout::DATABASE);
                if !root.join(&database).is_file() {
                    return Err("Incompatible Evidence Root".into());
                }
                let mut total = 0u64;
                std::fs::create_dir(copy.join(layout))?;
                let mut names = vec![
                    std::path::PathBuf::from(dokime_runtime::layout::IDENTITY),
                    std::path::PathBuf::from(dokime_runtime::layout::SETTINGS),
                ];
                for suffix in ["", "-wal", "-shm"] {
                    names.push(std::path::Path::new(layout).join(format!("{}{suffix}", dokime_runtime::layout::DATABASE)));
                }
                let telemetry = std::path::Path::new(layout).join("telemetry");
                if root.join(&telemetry).is_dir() {
                    std::fs::create_dir(copy.join(&telemetry))?;
                    for entry in std::fs::read_dir(root.join(&telemetry))? {
                        let entry = entry?;
                        if !entry.file_type()?.is_file() {
                            return Err("Diagnose Storage: Preserve Only Regular Telemetry Files".into());
                        }
                        names.push(telemetry.join(entry.file_name()));
                    }
                }
                for name in names {
                    let path = root.join(&name);
                    if !path.exists() {
                        continue;
                    }
                    let input = std::fs::File::open(path)?;
                    total = total.saturating_add(input.metadata()?.len());
                    if total > settings.retained_bytes.get() as u64 {
                        return Err(crate::error::Error::Capacity("Raise retained_bytes to Diagnose This Storage Copy".into()));
                    }
                    let mut output = std::fs::File::create(copy.join(&name))?;
                    let copied = std::io::copy(&mut input.take(settings.retained_bytes.get() as u64 + 1), &mut output)?;
                    if copied > settings.retained_bytes.get() as u64 {
                        return Err(crate::error::Error::Capacity("Storage Copy Exceeds retained_bytes".into()));
                    }
                }
            }
        }
        if copy.join(dokime_runtime::layout::IDENTITY).is_file() {
            // The Copy Never Reads or Removes the Original's Native Credentials
            dokime_runtime::services::detach_credentials(&copy)?;
        }
        // The detached copy has an existing identity but deliberately no claim.
        let mut diagnostic = settings.host(true)?;
        diagnostic.credentials = dokime_runtime::services::credential_namespace(&copy, &diagnostic.credentials)?;
        let host = dokime_runtime::Host::open(&copy, diagnostic, settings.services()).await?;
        host.shutdown().await?;
        drop(host);
        // The Scratch Copy Releases the Claim It Took at Open; Detached, It Holds No Other Credential.
        dokime_runtime::services::remove_credentials(&copy, &settings.credentials()?)?;
        if let Some(lease) = lease {
            // Unlock Before Closing, So the Root Is Free When the Command Returns.
            lease.unlock()?;
        }
        report["checks"].as_array_mut().unwrap().push("open_close_scratch_host".into());
        Ok(())
    }
    .await;
    if let Err(error) = &result {
        report["compatible"] = false.into();
        report["error"] = error.to_string().into();
        report["recovery"] = "Back Up the Existing Root; Choose a Fresh Root or Reset It Explicitly After Backup".into();
    }
    if args.json {
        crate::output::line(serde_json::to_string(&report)?)?;
    } else {
        crate::output::line(format!("Storage Diagnostics\n{}", serde_json::to_string_pretty(&report)?))?;
    }
    result.map_err(|error| match error {
        crate::error::Error::Capacity(_) => error,
        error => format!("{error}; Back Up the Existing Root and Choose a Fresh Root or Reset It Explicitly After Backup").into(),
    })
}

/* === Private Functions === */

/* === Tests === */
