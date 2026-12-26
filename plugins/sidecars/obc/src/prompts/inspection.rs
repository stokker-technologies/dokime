/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Operator Checkpoints

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::Prompt;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// What the Operator Decided About an Inspection.
#[derive(Prompt)]
#[dokime(
    label = "Charger Inspection",
    description = "Check that the charger status indicator is steady and no fault is shown, then record your observation."
)]
pub struct Inspection {
    #[dokime(label = "Operator Note", default = "")]
    pub note: String,
    #[dokime(label = "Charger Inspection Passed", default = false)]
    pub passed: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
