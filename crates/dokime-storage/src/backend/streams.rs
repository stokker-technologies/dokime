/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// One Append-Only Arrow IPC File per Stream Source and Scope, Indexed by the Chunk Catalog

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};

// Third Party Imports
use arrow_array::RecordBatch;
use arrow_schema::SchemaRef;
use rayon::prelude::*;
use rusqlite::{Connection, OptionalExtension, params};

// Local Imports
use super::{BackendFailure, db, integer, unsigned};
use crate::ipc::{self, BatchIndex, Checkpoint, Projection, Writer};
use harmos_storage::{Error, Result};

/* === Constants === */

/// Stream Files Live Beside the Database, With the Store's Telemetry.
pub(crate) const DIRECTORY: &str = "telemetry";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Writer's Open Stream Files and the Checkpoints Their Uncommitted Appends Roll Back To.
pub(super) struct Files {
    root: PathBuf,
    open: HashMap<i64, Writer>,
    touched: HashMap<i64, Checkpoint>,
    previews: super::previews::Previews,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Files {
    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn new(database: &Path, history: harmos_storage::StoreHistory, settings: super::BackendSettings) -> Self {
        Self {
            root: database.parent().map(|parent| parent.join(DIRECTORY)).unwrap_or_default(),
            open: HashMap::new(),
            touched: HashMap::new(),
            previews: super::previews::Previews::new(history, settings.previews, settings.preview_interval, settings.chunk_rows.get()),
        }
    }

    /// Advance a Sample File's Previews by a Chunk of This Write.
    pub(super) fn advance_previews(&mut self, connection: &Connection, file: i64, batch: &RecordBatch, last: u64) -> Result<()> {
        self.previews.advance(connection, &self.root, file, batch, last)
    }

    /// Start Building a Closed Sample Chunk's Preview Pyramids, Saved by [`Files::sync`].
    pub(super) fn preview_chunk(&mut self, chunk: i64, batch: &RecordBatch) {
        self.previews.chunk(chunk, batch);
    }

    /// The Stream File of a Source in This Scope, Created on First Use.
    pub(super) fn file(&mut self, connection: &Connection, source: &str, scope: Option<&str>, schema: SchemaRef) -> Result<i64> {
        self.open(connection, source, scope, schema)
    }

    /// Append One Encoded Batch to Its Source's File in This Scope, Creating the File on First Use.
    ///
    /// The bytes are durable only after [`Files::sync`], which the same transaction runs before it commits.
    pub(super) fn append(
        &mut self, connection: &Connection, source: &str, scope: Option<&str>, schema: SchemaRef, encoded: &ipc::Encoded,
    ) -> Result<(i64, BatchIndex)> {
        let file = self.open(connection, source, scope, schema)?;
        let writer = self.open.get_mut(&file).expect("opened stream files stay open");
        self.touched.entry(file).or_insert_with(|| writer.checkpoint());
        let index = writer.write(encoded).map_err(product)?;
        Ok((file, index))
    }

    /// Make Every Appended Batch Durable and Record Each File's New Committed End and Closed Chunks' Preview Pyramids,
    /// Built Meanwhile, in the Open Transaction.
    pub(super) fn sync(&mut self, connection: &Connection) -> Result<()> {
        // Each File Syncs on Its Own Core; Only Recording the Ends Needs the Connection.
        let touched = &self.touched;
        self.open
            .par_iter_mut()
            .filter(|(file, _)| touched.contains_key(file))
            .try_for_each(|(_, writer)| writer.sync().map_err(product))?;
        for file in self.touched.keys() {
            let checkpoint = self.open[file].checkpoint();
            connection
                .execute(
                    "UPDATE storage_stream_files SET end=?2,hash=?3 WHERE id=?1",
                    params![file, integer(checkpoint.end)?, checkpoint.hash],
                )
                .map_err(db)?;
        }
        self.previews.save(connection)
    }

    /// Settle a Write's Appends: After a Commit They Join Each File's Committed Prefix; After a Failure Each File Is
    /// Truncated Back to It, So the Next Append Follows Committed Bytes.
    pub(super) fn settle(&mut self, committed: bool) {
        self.previews.settle(committed);
        if committed {
            self.touched.clear();
            return;
        }
        for (file, checkpoint) in self.touched.drain() {
            if self.open.get_mut(&file).is_none_or(|writer| writer.rollback(&checkpoint).is_err()) {
                // A File That Cannot Be Truncated Is Reopened From Its Committed Checkpoint Before Its Next Append.
                self.open.remove(&file);
            }
        }
    }

    /// Delete the Files of Every Stream Whose Chunks Were All Reclaimed, After Their Catalog Rows Committed.
    pub(super) fn remove(&mut self, files: &[i64]) -> Result<()> {
        self.previews.forget(files);
        for file in files {
            self.open.remove(file);
            let path = path(&self.root, *file);
            match fs::remove_file(&path) {
                Ok(()) => ipc::sync_parent(&path).map_err(product)?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                Err(error) => return Err(Error::backend("Delete Stream File", BackendFailure::Transient, error)),
            }
        }
        Ok(())
    }

    fn open(&mut self, connection: &Connection, source: &str, scope: Option<&str>, schema: SchemaRef) -> Result<i64> {
        let existing: Option<(i64, u64, Vec<u8>)> = connection
            .query_row("SELECT id,end,hash FROM storage_stream_files WHERE source=?1 AND scope IS ?2", params![source, scope], |row| {
                Ok((row.get(0)?, unsigned(row, 1)?, row.get(2)?))
            })
            .optional()
            .map_err(db)?;
        if let Some((file, end, hash)) = existing {
            if !self.open.contains_key(&file) {
                // Resuming Truncates Any Bytes a Crash Left After the Committed End.
                let checkpoint = Checkpoint { end, hash };
                let writer = Writer::resume(&path(&self.root, file), &checkpoint).map_err(product)?;
                self.open.insert(file, writer);
            }
            return Ok(file);
        }
        fs::create_dir_all(&self.root).map_err(|source| Error::backend("Create Stream Directory", BackendFailure::Permanent, source))?;
        connection
            .execute("INSERT INTO storage_stream_files(source,scope,end,hash) VALUES(?1,?2,0,X'')", params![source, scope])
            .map_err(db)?;
        let file = connection.last_insert_rowid();
        let path = path(&self.root, file);
        // A Crash Before the Catalog Commits Can Leave This Name Behind; It Holds No Committed Batch.
        if path.exists() {
            fs::remove_file(&path).map_err(|source| Error::backend("Replace Stream File", BackendFailure::Permanent, source))?;
        }
        let writer = Writer::create(&path, schema).map_err(product)?;
        let checkpoint = writer.checkpoint();
        connection
            .execute("UPDATE storage_stream_files SET end=?2,hash=?3 WHERE id=?1", params![file, integer(checkpoint.end)?, checkpoint.hash])
            .map_err(db)?;
        self.open.insert(file, writer);
        Ok(file)
    }
}

/* === Public Functions === */

/// Read and Verify One Chunk's Projected Columns, Its Messages Between `offset` and `end`, From Its Stream File.
pub(super) fn read(
    root: &Path, file: i64, (offset, end, hash): (u64, u64, &[u8]), projection: &Projection, maximum: usize,
) -> Result<RecordBatch> {
    let path = path(root, file);
    let handle = File::open(&path).map_err(|source| Error::backend("Open Stream File", BackendFailure::Corrupt, source))?;
    let messages = ipc::read_span(&mut BufReader::new(handle), offset, end, hash, maximum).map_err(product)?;
    let batches = messages
        .iter()
        .map(|(buffer, index)| ipc::decode_query_buffer(buffer, index, projection, maximum).map_err(product))
        .collect::<Result<Vec<_>>>()?;
    match batches.as_slice() {
        [batch] => Ok(batch.clone()),
        _ => arrow_select::concat::concat_batches(
            &batches
                .first()
                .ok_or_else(|| Error::backend("Read Arrow Chunk", BackendFailure::Corrupt, std::io::Error::other("chunk holds no batch")))?
                .schema(),
            &batches,
        )
        .map_err(|source| Error::backend("Read Arrow Chunk", BackendFailure::Corrupt, source)),
    }
}

/* === Private Functions === */

fn path(root: &Path, file: i64) -> PathBuf {
    root.join(format!("stream-{file}.arrow"))
}

fn product(source: crate::Error) -> Error {
    Error::backend("Process Stream File", BackendFailure::Corrupt, source)
}

/* === Tests === */
