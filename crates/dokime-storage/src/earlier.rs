/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Roots Saved Before Evidence Had Its Own Folder

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
// Third Party Imports
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};
// Local Imports
use crate::store::{DATABASE, EVIDENCE, SPILL};
use crate::{Error, Result};

/* === Constants === */

/// Everything the Evidence Folder Now Holds, Moved Last-First So the Database Marks an Unfinished Move.
const MOVED: [&str; 3] = [SPILL, crate::backend::STREAMS, DATABASE];

/* === Structs === */

/// A Root With Its Database Beside the Identity, Opened Read-Only Until [`Earlier::finish`] Moves It.
pub struct Earlier {
    root: PathBuf,
    connection: Connection,
}

/* === Implementations === */

impl Earlier {
    /// The Earlier Root at `root`, If Its Database Still Sits at the Root.
    pub fn open(root: &Path) -> Result<Option<Self>> {
        let database = root.join(DATABASE);
        if !database.exists() {
            return Ok(None);
        }
        // A Write Connection Folds the Write-Ahead Log In, So the Moved Database Is Complete on Its Own.
        let connection = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let busy: i64 = connection.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
        if busy != 0 {
            return Err(Error::Conflict(format!("{}: Close Every Other Program Using This Root", database.display())));
        }
        Ok(Some(Self { root: root.to_owned(), connection }))
    }

    /// A Row of the Retired Administration Table, by Key.
    pub fn administration(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self.connection.query_row("SELECT payload FROM administration WHERE id=?1", [key], |row| row.get(0)).optional()?)
    }

    /// The Latest Payload of Every Stored Object of a Type, in Write Order.
    pub fn objects(&self, schema: &str) -> Result<Vec<Vec<u8>>> {
        let mut query = self.connection.prepare("SELECT item,data FROM storage_rows WHERE kind=1 AND schema_id=?1 ORDER BY position")?;
        let rows = query.query_map([schema], |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Vec<u8>>(1)?)))?;
        let mut latest = BTreeMap::new();
        for row in rows {
            let (item, data) = row?;
            let entry: serde_json::Value = serde_json::from_slice(&data)?;
            let payload = serde_json::from_value::<Vec<u8>>(entry["value"]["payload"].clone())?;
            latest.insert(item.unwrap_or_default(), payload);
        }
        Ok(latest.into_values().collect())
    }

    /// The Bytes of a Stored File With This Length and SHA-256 Digest.
    pub fn file(&self, length: u64, sha256: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut files = self.connection.prepare("SELECT id FROM storage_files WHERE length=?1")?;
        let ids = files
            .query_map([i64::try_from(length).map_err(|_| Error::Data("file length exceeds SQLite"))?], |row| row.get::<_, String>(0))?;
        let mut chunks = self.connection.prepare("SELECT data FROM storage_file_chunks WHERE id=?1 ORDER BY offset")?;
        for id in ids {
            let mut bytes = Vec::new();
            for chunk in chunks.query_map([id?], |row| row.get::<_, Vec<u8>>(0))? {
                bytes.extend_from_slice(&chunk?);
            }
            if Sha256::digest(&bytes).as_slice() == sha256 {
                return Ok(Some(bytes));
            }
        }
        Ok(None)
    }

    /// Clear the Rows `settings.toml` Now Holds and Move the Database and Stream Files Into the Evidence Folder.
    pub fn finish(self, moved: &[&str]) -> Result<()> {
        for key in moved {
            self.connection.execute("DELETE FROM administration WHERE id=?1", [key])?;
        }
        // The Checkpoint Left the Write-Ahead Files Empty and the Lock File Holds Nothing, So Only the Database Moves.
        drop(self.connection);
        for suffix in ["-wal", "-shm", ".lock"] {
            match fs::remove_file(self.root.join(format!("{DATABASE}{suffix}"))) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                removed => removed?,
            }
        }
        let evidence = self.root.join(EVIDENCE);
        fs::create_dir_all(&evidence)?;
        for name in MOVED {
            match fs::rename(self.root.join(name), evidence.join(name)) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                moved => moved?,
            }
        }
        Ok(())
    }
}
