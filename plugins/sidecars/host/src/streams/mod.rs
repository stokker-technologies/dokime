/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Streams: One Observer per Native Measurement, Each Feeding the Streams Its Fields Fill

/* === Modules === */

pub mod bluetooth;
pub mod cpu;
pub mod network;
pub mod system;
pub mod wifi;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::domain::telemetry::Probe;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// One Reading's Outcome; a Reading Without a Status Was Collected Successfully.
pub fn outcome(status: Option<String>, error: Option<String>) -> Probe {
    Probe {
        outcome: status.unwrap_or_else(|| "ok".into()),
        error: error.unwrap_or_default(),
    }
}

/* === Private Functions === */

/* === Tests === */
