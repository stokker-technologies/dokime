/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Own the Temporary Folder of a Throwaway Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

// Third Party Imports

// Local Imports
use crate::{Result, error::Error};

/* === Constants === */

const PREFIX: &str = "dokime-throwaway-";
const LOCK: &str = "owner.lock";
const REMOVALS: usize = 50;
const PAUSE: Duration = Duration::from_millis(100);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Folder Whose Lock Ends With Its Process, So a Later Host Can Tell a Killed One's Folder From a Running One's.
pub(crate) struct ThrowawayRoot {
    folder: PathBuf,
    lock: File,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ThrowawayRoot {
    /// Creates a Folder in the System's Temporary One, After Removing Those Killed Hosts Left There.
    pub(crate) fn create() -> Result<Self> {
        Self::create_in(&env::temp_dir())
    }

    fn create_in(parent: &Path) -> Result<Self> {
        sweep(parent);
        let folder = tempfile::Builder::new().prefix(PREFIX).tempdir_in(parent)?;
        let mut lock = File::create_new(folder.path().join(LOCK))?;
        lock.lock()?;
        // An Empty Lock Belongs to a Host That Has Not Taken It Yet.
        lock.write_all(b"held")?;
        Ok(Self { folder: folder.keep(), lock })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.folder
    }

    /// Removes the Folder, Waiting Briefly for a File That Windows Still Holds Open.
    pub(crate) async fn remove(self) -> Result<()> {
        let mut attempt = 0;
        let removed = loop {
            attempt += 1;
            match fs::remove_dir_all(&self.folder) {
                Err(_) if attempt < REMOVALS && self.folder.exists() => tokio::time::sleep(PAUSE).await,
                result => break result,
            }
        };
        drop(self.lock);
        match removed {
            Err(error) if self.folder.exists() => Err(Error::Invalid(format!(
                "Remove Throwaway Folder {}: {error}; Close the Program That Uses It, Then Delete It",
                self.folder.display()
            ))),
            _ => Ok(()),
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// Removes the Folders of Hosts That Are Gone; One That Cannot Be Read or Removed Now Waits for the Next Host.
fn sweep(parent: &Path) {
    for entry in fs::read_dir(parent).into_iter().flatten().flatten() {
        let left = entry.file_name().to_str().is_some_and(|name| name.starts_with(PREFIX))
            && entry.file_type().is_ok_and(|kind| kind.is_dir())
            && File::options()
                .read(true)
                .write(true)
                .open(entry.path().join(LOCK))
                .is_ok_and(|lock| lock.try_lock().is_ok() && lock.metadata().is_ok_and(|file| file.len() > 0));
        if left {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_new_host_removes_only_the_folders_of_hosts_that_are_gone() -> Result<()> {
        let parent = tempfile::tempdir()?;
        let running = ThrowawayRoot::create_in(parent.path())?;
        let killed = ThrowawayRoot::create_in(parent.path())?;
        let left = killed.path().to_owned();
        fs::write(left.join("evidence"), "kept by nobody")?;
        drop(killed);
        let starting = parent.path().join(format!("{PREFIX}starting"));
        fs::create_dir(&starting)?;
        File::create_new(starting.join(LOCK))?;

        let next = ThrowawayRoot::create_in(parent.path())?;
        assert_eq!((left.exists(), running.path().exists(), starting.exists()), (false, true, true));
        let folder = next.path().to_owned();
        next.remove().await?;
        assert!(!folder.exists());
        Ok(())
    }
}
