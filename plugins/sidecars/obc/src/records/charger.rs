/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Record Messages the Charger Procedures Publish

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::Record;
use dokime::plugin::RecordType;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The charger was initialized for this attempt.
#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Charger Initialized")]
pub struct Initialized {}

/// The supply was energized, with a note on why.
#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Charger Energized")]
pub struct Started {
    #[dokime(label = "Note")]
    pub note: String,
}

/// Protection opened the charger supply.
#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Protection Tripped")]
pub struct Faulted {
    #[dokime(label = "Fault")]
    pub fault: String,
}

/// The measurement and the operator's decision, together.
#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Measurement Completed")]
pub struct Completed {
    #[dokime(label = "Samples")]
    pub sample_count: u64,
    #[dokime(label = "Operator Answer")]
    pub prompt_action: String,
    #[dokime(label = "Operator Note")]
    pub operator_note: String,
    #[dokime(label = "Accepted")]
    pub accepted: bool,
}

/// The charger was left de-energized, with the procedure's decision.
#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Charger Disconnected")]
pub struct Stopped {
    #[dokime(label = "Accepted")]
    pub accepted: bool,
    #[dokime(label = "Tripped at Step")]
    pub tripped_at_step: u64,
}

/// The supply at the start and end of a steady-state hold.
#[derive(dokime::Record)]
#[dokime(package = "obc", identifier = "hold", label = "Supply Hold Event")]
pub struct HoldEvent {
    #[dokime(label = "Event")]
    pub event: String,
    #[dokime(label = "Elapsed Time", unit = "s")]
    pub elapsed_s: f64,
    #[dokime(label = "RMS Voltage", unit = "V")]
    pub voltage_rms_v: f64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Shared Charger Events Used by Several Templates.
pub fn catalog() -> Vec<RecordType> {
    vec![
        Initialized::record().into(),
        Started::record().into(),
        Completed::record().into(),
        Faulted::record().into(),
        Stopped::record().into(),
        HoldEvent::record().into(),
    ]
}

/* === Private Functions === */

/* === Tests === */
