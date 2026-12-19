/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

pub mod backend;
mod contract;
pub mod launch;
mod owner;
pub mod storage;

#[cfg(test)]
mod tests;

/* === Re-Exports === */

pub use contract::*;
pub use owner::DesktopSession;

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Constants === */

const DESKTOP_STORAGE_BACKUP_PROGRESS_BYTES: u64 = 1_048_576;

/* === Public Functions === */

pub fn storage_backup_destination(application: &crate::paths::ApplicationPaths) -> Result<StorageBackupDestination, DesktopSessionError> {
    let root = owned_storage_root(application)?;
    Ok(StorageBackupDestination {
        directory: root.path().display().to_string(),
        archive: root.backup_destination(time::OffsetDateTime::now_utc()).display().to_string(),
    })
}

pub async fn backup_reset_local_storage(
    application: &crate::paths::ApplicationPaths, session: &DesktopSession, destination: StorageBackupDestination,
) -> Result<DesktopSessionSnapshot, DesktopSessionError> {
    let root = owned_storage_root(application)?;
    root.verify(std::path::Path::new(&destination.directory))?;
    session.backup_and_reset_local_storage(root, destination.archive.into()).await
}

/* === Private Functions === */

fn owned_storage_root(application: &crate::paths::ApplicationPaths) -> Result<storage::StorageRoot, DesktopSessionError> {
    storage::StorageRoot::resolve(application.root.clone(), DESKTOP_STORAGE_BACKUP_PROGRESS_BYTES).map_err(|message| {
        DesktopSessionError::StorageReset {
            reason: StorageResetReason::Failed,
            message,
        }
    })
}
