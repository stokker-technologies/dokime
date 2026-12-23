/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Serve a Throwaway Host for a Test and Leave Nothing Behind

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
};

// Third Party Imports
use tokio::io::{AsyncBufReadExt, BufReader};

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// The Throwaway Folders in a Temporary Folder.
fn folders(temporary: &Path) -> Result<Vec<PathBuf>, std::io::Error> {
    fs::read_dir(temporary)?.map(|entry| entry.map(|entry| entry.path())).collect()
}

/* === Tests === */

#[test]
fn a_throwaway_host_leaves_no_folder_and_removes_a_killed_ones() -> Result<(), Box<dyn std::error::Error>> {
    super::credentials::run(Box::pin(async {
        tokio::time::timeout(super::HANG_GUARD, async {
            let temporary = super::credentials::tempdir()?;
            let usual = super::credentials::tempdir()?;
            let usual = usual.path().join("credentials");
            let start = async || -> Result<_, Box<dyn std::error::Error>> {
                let mut host = super::command()
                    .envs(["TMP", "TEMP", "TMPDIR"].map(|name| (name, temporary.path())))
                    .env("DOKIME_CREDENTIAL_NAMESPACE", format!("file:{}", usual.display()))
                    .args(["server", "--throwaway", "--stop-on-input-end"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()?;
                let mut lines = BufReader::new(host.stdout.take().unwrap()).lines();
                let endpoint = lines.next_line().await?.ok_or("Start Host: Missing Listener Announcement")?;
                Ok((host, endpoint))
            };

            let (mut killed, _) = start().await?;
            let left = folders(temporary.path())?;
            assert_eq!(left.len(), 1);
            killed.kill().await?;

            // The Next Host Is Empty, Whatever This Machine Has Installed, and Clears What the Killed One Left.
            let (mut host, endpoint) = start().await?;
            let running = folders(temporary.path())?;
            assert_eq!(running.len(), 1);
            assert_ne!(running, left);
            let listed: serde_json::Value =
                serde_json::from_str(&super::run(&["--endpoint", &endpoint, "execution", "list", "--json"]).await?)?;
            assert!(listed["executions"].as_array().is_none_or(Vec::is_empty), "{listed}");
            drop(host.stdin.take());
            assert!(host.wait().await?.success());
            assert_eq!(folders(temporary.path())?.len(), 0);
            // The Credentials This User Normally Works With Were Never Opened.
            assert!(!usual.exists());
            Ok(())
        })
        .await?
    }))
}
