/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// The Read Gate: New Reads Yield Briefly So the Writer Can Restart an Outgrown WAL

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

// Third Party Imports

// Local Imports
use crate::StorageSettings;
use crate::store::off_worker;

/* === Constants === */

thread_local! {
    /// Reads This Thread Holds.
    static HELD: Cell<usize> = const { Cell::new(0) };
}

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Every Read Transaction on the Database Enters Here. SQLite Restarts Its WAL Only at an Instant With No Read
/// Transaction, Which Overlapping Reads Never Leave; a Drain Makes That Instant by Holding New Reads Until the
/// In-Flight Ones End and the Writer Truncates the Log.
pub(crate) struct ReadGate {
    wal: PathBuf,
    limit: u64,
    wait: Duration,
    turns: Mutex<Turns>,
    changed: Condvar,
}

#[derive(Default)]
struct Turns {
    closed: bool,
    draining: bool,
    /// Raised at Each Drain, So Reads Admitted After It Never Count as Its Blockers.
    generation: u64,
    /// Read Transactions in Flight by the Generation They Entered In.
    reads: BTreeMap<u64, usize>,
    /// The Newest Generation a Drain Gave Up On; No Drain Starts Until Its Reads End.
    stalled: Option<u64>,
    /// Reads Held at a Closed Gate During the Current Drain, and How Long They Waited in All.
    held: u64,
    held_for: Duration,
    #[cfg(test)]
    drains: u64,
}

/// One Admitted Read Transaction; It Leaves the Gate When Dropped.
pub(crate) struct Pass {
    gate: Arc<ReadGate>,
    generation: u64,
    _nested: Option<Nested>,
}

/// Marks This Thread as Holding a Read, So Its Nested Reads Pass a Closed Gate Instead of Waiting on Their Own Drain.
pub(crate) struct Nested(());

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ReadGate {
    pub(crate) fn new(database: &Path, settings: &StorageSettings) -> Arc<Self> {
        let mut wal = database.as_os_str().to_os_string();
        wal.push("-wal");
        Arc::new(Self {
            wal: wal.into(),
            limit: settings.wal_bytes,
            wait: settings.wal_drain_wait,
            turns: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    pub(crate) fn limit(&self) -> u64 {
        self.limit
    }

    /// Admit a Read Held on This Thread; `nested` Is Whether Its Caller Already Holds One.
    pub(crate) fn pooled(self: &Arc<Self>, nested: bool) -> Pass {
        self.admit(nested, true)
    }

    /// Admit a Read Session's Pinned Snapshot, Which Lives Until the Session Drops on Any Thread.
    pub(crate) fn session(self: &Arc<Self>) -> Pass {
        self.admit(nested(), false)
    }

    fn admit(self: &Arc<Self>, nested: bool, local: bool) -> Pass {
        let mut turns = self.lock();
        if turns.closed && !nested {
            let started = Instant::now();
            turns = off_worker(|| self.changed.wait_while(turns, |turns| turns.closed)).unwrap_or_else(PoisonError::into_inner);
            turns.held += 1;
            turns.held_for += started.elapsed();
        }
        let generation = turns.generation;
        *turns.reads.entry(generation).or_default() += 1;
        Pass {
            gate: self.clone(),
            generation,
            _nested: local.then(Nested::new),
        }
    }

    /// Called After Each Writer Turn: Claim a Drain When the WAL Outgrew Its Limit and None Is Running or Stalled.
    pub(crate) fn start_drain(&self) -> bool {
        if fs::metadata(&self.wal).map_or(0, |metadata| metadata.len()) <= self.limit {
            return false;
        }
        let mut turns = self.lock();
        if turns.draining || turns.stalled.is_some() {
            return false;
        }
        turns.draining = true;
        true
    }

    /// Close the Gate and Wait for the Reads in Flight; on Timeout, Reopen and Stall Drains Until Those Reads End.
    pub(crate) fn hold(&self) -> bool {
        let mut turns = self.lock();
        turns.closed = true;
        let blockers = turns.generation;
        turns.generation += 1;
        let (mut turns, _) =
            self.changed.wait_timeout_while(turns, self.wait, |turns| !turns.reads.is_empty()).unwrap_or_else(PoisonError::into_inner);
        if turns.reads.is_empty() {
            return true;
        }
        turns.stalled = Some(blockers);
        self.open(turns, false);
        false
    }

    /// Reopen the Gate After the Writer's Checkpoint Turn.
    pub(crate) fn finish(&self, truncated: bool) {
        self.open(self.lock(), truncated);
    }

    fn open(&self, mut turns: MutexGuard<'_, Turns>, truncated: bool) {
        tracing::debug!(
            target: "dokime_storage::wal",
            truncated,
            held_reads = turns.held,
            held_ms = turns.held_for.as_millis() as u64,
            "WAL Drain"
        );
        turns.closed = false;
        turns.draining = false;
        turns.held = 0;
        turns.held_for = Duration::ZERO;
        #[cfg(test)]
        {
            turns.drains += 1;
        }
        self.changed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn drains(&self) -> u64 {
        self.lock().drains
    }

    /// Wait for the Drain Count to Reach `count`; the Bound Is a Hang Guard Only.
    #[cfg(test)]
    pub(crate) fn await_drains(&self, count: u64) {
        let turns = self.lock();
        let (turns, _) = off_worker(|| self.changed.wait_timeout_while(turns, Duration::from_secs(60), |turns| turns.drains < count))
            .unwrap_or_else(PoisonError::into_inner);
        assert!(turns.drains >= count, "Drain {count} Never Finished");
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let mut turns = self.gate.lock();
        if let Some(reads) = turns.reads.get_mut(&self.generation) {
            *reads -= 1;
            if *reads == 0 {
                turns.reads.remove(&self.generation);
            }
        }
        if turns.stalled.is_some_and(|stalled| turns.reads.range(..=stalled).next().is_none()) {
            turns.stalled = None;
        }
        self.gate.changed.notify_all();
    }
}

impl Nested {
    pub(crate) fn new() -> Self {
        HELD.with(|held| held.set(held.get() + 1));
        Self(())
    }
}

impl Drop for Nested {
    fn drop(&mut self) {
        HELD.with(|held| held.set(held.get() - 1));
    }
}

/* === Public Functions === */

/// Whether This Thread Already Holds a Read.
pub(crate) fn nested() -> bool {
    HELD.with(|held| held.get() > 0)
}

/* === Private Functions === */

/* === Tests === */
