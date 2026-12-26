/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Storage Flush Policy

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{num::NonZeroUsize, time::Duration};

// Third Party Imports

// Local Imports
use crate::Store;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, Copy, Debug)]
pub struct StorageSettings {
    pub flush_rows: NonZeroUsize,
    pub flush_interval: Duration,
    pub pending_bytes: NonZeroUsize,
    /// Harmos Persists Queued Writes at Least This Often; Shorter Is Snappier, Longer Writes Less Often.
    pub write_flush_interval: Duration,
    /// Harmos Persists Queued Writes Early Once They Reach This Many Encoded Bytes.
    pub write_flush_bytes: NonZeroUsize,
    pub query_bytes: NonZeroUsize,
    pub previews: PreviewSettings,
    /// The WAL Size That Starts a Drain: New Reads Wait While the In-Flight Ones End and the Writer Truncates the Log.
    pub wal_bytes: u64,
    /// The Longest a Drain Holds New Reads Waiting for In-Flight Ones; Past It the Drain Gives Up Until They End.
    pub wal_drain_wait: Duration,
}

#[derive(Clone, Copy, Debug)]
pub struct PreviewSettings {
    /// The Least Time Buckets a Closed Chunk's Finest Preview Level Splits Its Span Into, So a Display of Up to This
    /// Many Bins Merges Chunk Buckets Instead of Reading Rows.
    pub chunk_buckets: NonZeroUsize,
    /// The Most Fine Value Bins a Field's Histogram Keeps; a Plot's Bins Rebin Them Within One Fine Width.
    pub histogram_bins: NonZeroUsize,
    /// The Least Time From One Live Plot Page's Start to the Next; Changes in Between Coalesce Into One Page.
    pub refresh_interval: Duration,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn storage_settings(&self) -> StorageSettings {
        self.settings
    }
}

/* === Public Functions === */

pub fn storage_defaults() -> StorageSettings {
    StorageSettings {
        flush_rows: NonZeroUsize::new(65_536).unwrap(),
        flush_interval: Duration::from_secs(5),
        pending_bytes: NonZeroUsize::new(64 * 1024 * 1024).unwrap(),
        // Each Commit Rewrites Its Catalog Pages Once; Half a Second Halves WAL Writes Against 100 ms at Little Live Cost.
        write_flush_interval: Duration::from_millis(500),
        write_flush_bytes: NonZeroUsize::new(1024 * 1024).unwrap(),
        query_bytes: NonZeroUsize::new(64 * 1024 * 1024).unwrap(),
        previews: PreviewSettings {
            chunk_buckets: NonZeroUsize::new(1024).unwrap(),
            histogram_bins: NonZeroUsize::new(4096).unwrap(),
            refresh_interval: Duration::from_millis(200),
        },
        wal_bytes: 64 << 20,
        // Pooled Reads Are Single Queries of Tens of Milliseconds; a Quarter Second Covers Them, While a Read Held
        // Longer (a Report Capture or Archive) Is Better Left Running Than Waited On.
        wal_drain_wait: Duration::from_millis(250),
    }
}

/* === Private Functions === */

/* === Tests === */
