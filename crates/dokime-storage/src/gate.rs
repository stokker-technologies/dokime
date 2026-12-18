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
    /// When the Running Drain Closed the Gate; None While It Is Open.
    closed: Option<Instant>,
    draining: bool,
    /// Raised at Each Drain, So Reads Admitted After It Never Count as Its Blockers.
    generation: u64,
    /// Read Transactions in Flight by the Generation They Entered In.
    reads: BTreeMap<u64, usize>,
    /// Read Sessions in Flight; While One Is Open, Pooled Reads Pass a Closed Gate, as They May Be That Session's Own.
    sessions: usize,
    /// The Newest Generation a Drain Gave Up On; No Drain Starts Until Its Reads End.
    stalled: Option<u64>,
    /// Reads Held at the Closed Gate, and the Sum of How Long After the Close Each Arrived.
    held: u32,
    arrivals: Duration,
    #[cfg(test)]
    drains: u64,
}

/// One Admitted Read Transaction; It Leaves the Gate When Dropped.
pub(crate) struct Pass {
    gate: Arc<ReadGate>,
    generation: u64,
    session: bool,
    _nested: Option<Nested>,
}

/// A Claimed Drain; Dropping It Reopens the Gate, However the Drain Ends.
pub(crate) struct Drain {
    gate: Arc<ReadGate>,
    pub(crate) truncated: bool,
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
        self.admit(nested, false)
    }

    /// Admit a Read Session's Pinned Snapshot, Which Lives Until the Session Drops on Any Thread.
    pub(crate) fn session(self: &Arc<Self>) -> Pass {
        self.admit(nested(), true)
    }

    fn admit(self: &Arc<Self>, nested: bool, session: bool) -> Pass {
        let held = |turns: &Turns| turns.closed.is_some() && !nested && (session || turns.sessions == 0);
        let mut turns = self.lock();
        if held(&turns) {
            if let Some(closed) = turns.closed {
                turns.held += 1;
                turns.arrivals += closed.elapsed();
            }
            #[cfg(test)]
            self.changed.notify_all();
            turns = off_worker(|| self.changed.wait_while(turns, |turns| held(turns))).unwrap_or_else(PoisonError::into_inner);
        }
        let generation = turns.generation;
        *turns.reads.entry(generation).or_default() += 1;
        turns.sessions += usize::from(session);
        Pass {
            gate: self.clone(),
            generation,
            session,
            _nested: (!session).then(Nested::new),
        }
    }

    /// Called After Each Writer Turn: Claim a Drain When the WAL Outgrew Its Limit and None Is Running or Stalled.
    pub(crate) fn start_drain(self: &Arc<Self>) -> Option<Drain> {
        if fs::metadata(&self.wal).map_or(0, |metadata| metadata.len()) <= self.limit {
            return None;
        }
        let mut turns = self.lock();
        if turns.draining || turns.stalled.is_some() {
            return None;
        }
        turns.draining = true;
        Some(Drain { gate: self.clone(), truncated: false })
    }

    fn lock(&self) -> MutexGuard<'_, Turns> {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether No Drain Runs and None Can Start Until the Reads a Drain Gave Up On End.
    #[cfg(test)]
    pub(crate) fn stalled(&self) -> bool {
        let turns = self.lock();
        !turns.draining && turns.stalled.is_some()
    }

    /// Wait Until `condition` Holds; the Bound Is a Hang Guard Only.
    #[cfg(test)]
    fn await_turns(&self, condition: impl Fn(&Turns) -> bool) {
        let turns = self.lock();
        let (turns, _) = off_worker(|| self.changed.wait_timeout_while(turns, Duration::from_secs(60), |turns| !condition(turns)))
            .unwrap_or_else(PoisonError::into_inner);
        assert!(condition(&turns), "the gate never reached the awaited state");
    }

    #[cfg(test)]
    pub(crate) fn await_drains(&self, count: u64) {
        self.await_turns(|turns| turns.drains >= count);
    }

    /// Wait Until a Drain Has Closed the Gate; the Writer Spawns It, So It May Not Have Run Yet.
    #[cfg(test)]
    pub(crate) fn await_closed(&self) {
        self.await_turns(|turns| turns.closed.is_some());
    }

    #[cfg(test)]
    pub(crate) fn await_held(&self, count: u32) {
        self.await_turns(|turns| turns.held >= count);
    }
}

impl Drain {
    /// Close the Gate and Wait for the Reads in Flight; on Timeout, Give Up and Stall Drains Until Those Reads End.
    pub(crate) fn hold(&mut self) -> bool {
        let mut turns = self.gate.lock();
        turns.closed = Some(Instant::now());
        let blockers = turns.generation;
        turns.generation += 1;
        self.gate.changed.notify_all();
        let (mut turns, _) = self
            .gate
            .changed
            .wait_timeout_while(turns, self.gate.wait, |turns| !turns.reads.is_empty())
            .unwrap_or_else(PoisonError::into_inner);
        if turns.reads.is_empty() {
            return true;
        }
        turns.stalled = Some(blockers);
        false
    }
}

impl Drop for Drain {
    fn drop(&mut self) {
        let mut turns = self.gate.lock();
        let held_for = turns.closed.map_or(Duration::ZERO, |closed| closed.elapsed() * turns.held).saturating_sub(turns.arrivals);
        tracing::debug!(
            target: "dokime_storage::wal",
            truncated = self.truncated,
            held_reads = turns.held,
            held_ms = held_for.as_millis() as u64,
            "WAL Drain"
        );
        turns.closed = None;
        turns.draining = false;
        turns.held = 0;
        turns.arrivals = Duration::ZERO;
        #[cfg(test)]
        {
            turns.drains += 1;
        }
        self.gate.changed.notify_all();
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let mut turns = self.gate.lock();
        turns.sessions -= usize::from(self.session);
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
