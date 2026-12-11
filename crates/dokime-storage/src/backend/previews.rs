/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Sample Stream Previews Advanced by Every Committed Chunk and Saved at the Store's Flush Cadence.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

// Third Party Imports
use arrow_array::RecordBatch;
use rusqlite::{Connection, params};

// Local Imports
use super::{BackendFailure, db, integer, unsigned};
use crate::PreviewSettings;
use crate::telemetry::aggregates::Statistics;
use crate::telemetry::layout;
use harmos_storage::{Error, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Writer's Running Previews of Sample Stream Files.
///
/// Saving every chunk's previews would rewrite each field's envelope at the storage cadence, so a
/// file's previews are saved once its unsaved rows or their age reach the store's flush settings;
/// a read extends a saved preview with the chunks committed after it.
pub(super) struct Previews {
    settings: PreviewSettings,
    interval: Duration,
    rows: usize,
    open: HashMap<i64, Running>,
    touched: HashSet<i64>,
}

struct Running {
    statistics: Statistics,
    through: u64,
    unsaved: usize,
    saved: Instant,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Previews {
    pub(super) fn new(settings: PreviewSettings, interval: Duration, rows: usize) -> Self {
        Self {
            settings,
            interval,
            rows,
            open: HashMap::new(),
            touched: HashSet::new(),
        }
    }

    /// Advance a Sample File's Previews by One Chunk About to Commit, Saving Them When Due.
    pub(super) fn advance(&mut self, connection: &Connection, root: &Path, file: i64, batch: &RecordBatch, last: u64) -> Result<()> {
        if !self.open.contains_key(&file) {
            let running = self.load(connection, root, file)?;
            self.open.insert(file, running);
        }
        let running = self.open.get_mut(&file).expect("loaded previews stay open");
        self.touched.insert(file);
        running.statistics.advance(&layout::adapt_chunk(batch).map_err(product)?).map_err(product)?;
        running.through = last;
        running.unsaved += batch.num_rows();
        if running.unsaved >= self.rows || running.saved.elapsed() >= self.interval {
            running.statistics.save(connection, file, last).map_err(product)?;
            running.unsaved = 0;
            running.saved = Instant::now();
        }
        Ok(())
    }

    /// Keep Advanced Previews After a Commit; After a Failure Reload Them From What Committed.
    pub(super) fn settle(&mut self, committed: bool) {
        for file in self.touched.drain() {
            if !committed {
                self.open.remove(&file);
            }
        }
    }

    pub(super) fn forget(&mut self, files: &[i64]) {
        for file in files {
            self.open.remove(file);
        }
    }

    /// A File's Saved Previews, Advanced by the Chunks Committed After Them.
    fn load(&self, connection: &Connection, root: &Path, file: i64) -> Result<Running> {
        let (mut statistics, through) = Statistics::load(connection, file, self.settings).map_err(product)?;
        let mut query =
            connection.prepare_cached("SELECT id,last FROM arrow_chunks WHERE file=?1 AND first>?2 ORDER BY first").map_err(db)?;
        let chunks = query
            .query_map(params![file, integer(through)?], |row| Ok((row.get::<_, i64>(0)?, unsigned(row, 1)?)))
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let mut last = through;
        let mut unsaved = 0;
        for (chunk, end) in chunks {
            let batch = super::columns::read_samples(connection, root, chunk)?;
            statistics.advance(&layout::adapt_chunk(&batch).map_err(product)?).map_err(product)?;
            unsaved += batch.num_rows();
            last = end;
        }
        Ok(Running {
            statistics,
            through: last,
            unsaved,
            saved: Instant::now(),
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn product(source: crate::Error) -> Error {
    Error::backend("Advance Sample Previews", BackendFailure::Corrupt, source)
}

/* === Tests === */
