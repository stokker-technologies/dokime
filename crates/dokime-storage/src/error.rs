/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::borrow::Cow;

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Close Arrow Storage: Join Its Flush Worker: {0}")]
    Worker(#[from] tokio::task::JoinError),

    #[error("{0}")]
    NotFound(String),

    #[error("Read Arrow Evidence: {0}; Restore a Valid Backup")]
    Corrupt(&'static str),

    #[error("Process Arrow Evidence: {0}; Check the Stream Contract")]
    Data(&'static str),

    /// An Expression or Plot That Cannot Be Evaluated as Declared, Whatever Evidence the Host Holds.
    #[error("{0}")]
    Declaration(Cow<'static, str>),

    #[error("Read Arrow Evidence: Reduce the Selected Batch ({budget}: {reached} > {limit})")]
    Budget { budget: &'static str, limit: u64, reached: u64 },

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    AlreadyExists(String),

    #[error("{0}")]
    Permission(String),

    #[error("Cannot Open Evidence Root: {0}. Select a fresh storage root; the old folder is preserved")]
    Incompatible(String),

    #[error("Evidence storage failed; check the storage root and retry: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("Cannot access evidence files; check permissions and available space: {0}")]
    Io(#[from] std::io::Error),

    #[error("Cannot decode evidence; back up the root and restore a valid copy: {0}")]
    Decode(#[from] prost::DecodeError),

    #[error("Cannot read stream evidence; restore a valid evidence root: {0}")]
    Arrow(#[from] arrow_schema::ArrowError),

    #[error("{0}")]
    Invalid(String),

    #[error("Evaluate Stored Evidence: {0}")]
    Query(#[from] harmos_storage::Error),

    #[error("Evaluate Stored Evidence: {0}")]
    Engine(#[from] harmos_query::Error),

    #[error("Read Stream Summary: Restore a Valid Backup: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Read Stream Preview: Restore a Valid Backup: {0}")]
    Preview(#[from] postcard::Error),

    #[error("Export Evidence: Check the Archive Destination: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("Read Host Settings: Fix or Remove {path}: {reason}")]
    Settings { path: String, reason: String },
}

/* === Traits === */

/* === Implementations === */

impl Error {
    /// Whether a Retry Can Succeed: SQLite Was Busy or Locked, or a Storage Backend Called Its Failure Transient.
    pub fn transient(&self) -> bool {
        match self {
            Self::Database(error) => {
                matches!(error.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
            }
            Self::Query(error) => matches!(error.backend_failure(), Some(harmos_storage::BackendFailure::Transient)),
            _ => false,
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_busy_database_is_transient() {
        let busy = rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None);
        assert!(Error::Database(busy).transient());
        assert!(!Error::Io(std::io::Error::other("disk full")).transient());
    }
}
