/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Sample Stream Previews Advanced by Every Committed Chunk and Saved at the Store's Flush Cadence, and Closed Chunks'
// Time Bucket Pyramids Built Beside the Write That Closes Them.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

// Third Party Imports
use arrow_array::RecordBatch;
use rusqlite::{Connection, params};

// Local Imports
use super::{BackendFailure, db, integer, unsigned};
use crate::PreviewSettings;
use crate::telemetry::previews::{self, Envelope, Pyramid};
use harmos_storage::{Error, Result, StorageCursor, StoreHistory};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// A Closed Chunk's Field Pyramids, Delivered by the Thread Pool.
type Built = Receiver<crate::Result<Vec<(String, Pyramid)>>>;

/* === Structs === */

/// The Writer's Running Previews of Sample Stream Files.
///
/// Saving every chunk's previews would rewrite each field's envelope at the storage cadence, so a
/// file's previews are saved once its unsaved rows or their age reach the store's flush settings;
/// a read extends a saved preview with the rows committed after it. A closed chunk's time buckets
/// are built on the thread pool while its write goes on and saved once, before that write commits.
pub(super) struct Previews {
    history: StoreHistory,
    settings: PreviewSettings,
    interval: Duration,
    rows: usize,
    open: HashMap<i64, Running>,
    touched: HashSet<i64>,
    /// The Pyramids of Chunks This Write Closed, by Chunk.
    building: Vec<(i64, Built)>,
}

struct Running {
    /// Each Numeric Field's Envelope.
    fields: BTreeMap<String, Envelope>,
    through: u64,
    unsaved: usize,
    saved: Instant,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Previews {
    pub(super) fn new(history: StoreHistory, settings: PreviewSettings, interval: Duration, rows: usize) -> Self {
        Self {
            history,
            settings,
            interval,
            rows,
            open: HashMap::new(),
            touched: HashSet::new(),
            building: Vec::new(),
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
        running.extend(&self.history, self.settings, batch, last)?;
        running.unsaved += batch.num_rows();
        if running.unsaved >= self.rows || running.saved.elapsed() >= self.interval {
            running.save(connection, file)?;
            running.unsaved = 0;
            running.saved = Instant::now();
        }
        Ok(())
    }

    /// Start Building a Closed Sample Chunk's Time Bucket Pyramids Off the Writer; [`Previews::save`] Saves Them.
    pub(super) fn chunk(&mut self, chunk: i64, batch: &RecordBatch) {
        let (sender, built) = mpsc::channel();
        let (batch, buckets) = (batch.clone(), self.settings.chunk_buckets);
        // A Failed Build Drops Its Sender, Failing the Write Instead of the Pool.
        rayon::spawn(move || {
            if let Ok(built) = panic::catch_unwind(AssertUnwindSafe(|| previews::pyramids(&batch, buckets))) {
                _ = sender.send(built);
            }
        });
        self.building.push((chunk, built));
    }

    /// Save the Pyramids of the Chunks This Write Closed Once; They Never Change Afterwards.
    pub(super) fn save(&mut self, connection: &Connection) -> Result<()> {
        let mut buckets = connection.prepare_cached("INSERT INTO chunk_buckets VALUES(?1,?2,?3,?4)").map_err(db)?;
        let mut totals = connection.prepare_cached("INSERT INTO chunk_totals VALUES(?1,?2,?3,?4)").map_err(db)?;
        for (chunk, built) in self.building.drain(..) {
            let built = built.recv().map_err(|source| Error::backend("Build Chunk Previews", BackendFailure::Corrupt, source))?;
            for (field, pyramid) in built.map_err(product)? {
                if let Some((finest, _)) = pyramid.levels.first() {
                    totals.execute(params![chunk, field, previews::totals_width(*finest), pyramid.totals]).map_err(db)?;
                }
                for (width, payload) in pyramid.levels {
                    buckets.execute(params![chunk, field, width, payload]).map_err(db)?;
                }
            }
        }
        Ok(())
    }

    /// Keep Advanced Previews After a Commit; After a Failure Reload Them From What Committed.
    pub(super) fn settle(&mut self, committed: bool) {
        self.building.clear();
        for file in self.touched.drain() {
            if !committed {
                self.open.remove(&file);
            }
        }
    }

    /// Save and Drop the Running Previews of Files Closed for Idleness; a Later Write Reloads Them.
    pub(super) fn close(&mut self, connection: &Connection, files: &[i64]) -> Result<()> {
        for file in files {
            if let Some(mut running) = self.open.remove(file)
                && running.unsaved > 0
            {
                running.save(connection, *file)?;
            }
        }
        Ok(())
    }

    pub(super) fn forget(&mut self, files: &[i64]) {
        for file in files {
            self.open.remove(file);
        }
    }

    /// A File's Saved Previews, Advanced by the Chunks Committed After Them; Saved Previews of Other Settings Are
    /// Rebuilt From the File's First Chunk.
    fn load(&self, connection: &Connection, root: &Path, file: i64) -> Result<Running> {
        let mut query = connection.prepare_cached("SELECT field,through,payload FROM stream_previews WHERE file=?1").map_err(db)?;
        let saved = query
            .query_map([file], |row| Ok((row.get::<_, String>(0)?, unsigned(row, 1)?, row.get::<_, Vec<u8>>(2)?)))
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        let through = saved.iter().map(|(_, through, _)| *through).min().unwrap_or(0);
        let fields = saved
            .into_iter()
            .map(|(field, through, payload)| {
                let cut = StorageCursor {
                    history: self.history.clone(),
                    sequence: through,
                };
                Ok((field.clone(), previews::open(self.settings, &field, cut, Some(payload)).map_err(product)?))
            })
            .collect::<Result<BTreeMap<_, _>>>()
            .ok()
            .filter(|fields| fields.values().all(|envelope| envelope.source_cut().sequence == through));
        let (mut running, through) = match fields {
            Some(fields) => (
                Running {
                    fields,
                    through,
                    unsaved: 0,
                    saved: Instant::now(),
                },
                through,
            ),
            None => (
                Running {
                    fields: BTreeMap::new(),
                    through: 0,
                    unsaved: 0,
                    saved: Instant::now(),
                },
                0,
            ),
        };
        let mut query =
            connection.prepare_cached("SELECT id,last FROM arrow_chunks WHERE file=?1 AND last>?2 ORDER BY first").map_err(db)?;
        let chunks = query
            .query_map(params![file, integer(through)?], |row| Ok((row.get::<_, i64>(0)?, unsigned(row, 1)?)))
            .map_err(db)?
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(db)?;
        for (chunk, end) in chunks {
            // A Merged Chunk Can Begin Before the Saved Previews End; Only Its Later Rows Extend Them.
            let batch = super::columns::read_samples(connection, root, chunk)?;
            let positions = super::columns::sample_positions(&batch)?;
            let skip = positions.values().iter().take_while(|position| **position <= through).count();
            let batch = batch.slice(skip, batch.num_rows() - skip);
            running.extend(&self.history, self.settings, &batch, end)?;
            running.unsaved += batch.num_rows();
        }
        Ok(running)
    }
}

impl Running {
    /// Advance Every Numeric Field's Envelope by One Stored Chunk Ending at `last`.
    fn extend(&mut self, history: &StoreHistory, settings: PreviewSettings, batch: &RecordBatch, last: u64) -> Result<()> {
        for field in previews::numeric_fields(batch).map_err(product)? {
            let envelope = match self.fields.entry(field) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    // A Field First Seen Now Has No Earlier Values in This File, Since Its Schema Is Frozen.
                    let cut = StorageCursor {
                        history: history.clone(),
                        sequence: self.through,
                    };
                    let envelope = previews::open(settings, entry.key(), cut, None).map_err(product)?;
                    entry.insert(envelope)
                }
            };
            envelope.advance(last).map_err(query)?;
            envelope.extend(batch, &mut || Ok(())).map_err(query)?;
        }
        self.through = last;
        Ok(())
    }

    /// Save Every Field's Envelope Through the Last Position of the Chunks It Covers.
    fn save(&mut self, connection: &Connection, file: i64) -> Result<()> {
        for (field, envelope) in &mut self.fields {
            envelope.advance(self.through).map_err(query)?;
            let Some((start, end)) = previews::bounds(envelope) else { continue };
            connection
                .prepare_cached("INSERT INTO stream_previews VALUES(?1,?2,?3,?4,?5,1,?6) ON CONFLICT(file,field) DO UPDATE SET through=excluded.through,start_ns=excluded.start_ns,end_ns=excluded.end_ns,encoding=1,payload=excluded.payload")
                .map_err(db)?
                .execute(params![file, field, integer(self.through)?, start, end, envelope.continuation().map_err(query)?])
                .map_err(db)?;
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn product(source: crate::Error) -> Error {
    Error::backend("Advance Sample Previews", BackendFailure::Corrupt, source)
}
fn query(source: harmos_query::Error) -> Error {
    Error::backend("Advance Sample Previews", BackendFailure::Corrupt, source)
}

/* === Tests === */
