/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// File Capture Operations

/* === Modules === */

pub mod copy;
pub mod mirror;
pub mod stop;
pub mod stream;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Host-Owned File Capture Bounds; Requests Carry No Limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureSettings {
    pub maximum_files: usize,
    pub maximum_bytes: u64,
    pub maximum_captures: usize,
    pub scan_entries: usize,
}

/// Running File Captures, Each Owned by the Execution That Started It.
pub struct Captures {
    settings: CaptureSettings,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            maximum_files: 64,
            maximum_bytes: 256 * 1024 * 1024,
            maximum_captures: 256,
            scan_entries: 100_000,
        }
    }
}

impl Captures {
    pub fn new(settings: CaptureSettings) -> Self {
        Self { settings }
    }
    /// The Host's Capture Bounds.
    pub fn settings(&self) -> &CaptureSettings {
        &self.settings
    }
    /// Stops Every Running Capture of an Ending Execution Before Its Evidence Closes; No Capture Runs Yet.
    pub async fn settle(&self, _execution: &str) {}
    /// Forgets an Execution's Captures Without Stopping Them; Used After Its Evidence Closed.
    pub fn discard(&self, _execution: &str) {}
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
