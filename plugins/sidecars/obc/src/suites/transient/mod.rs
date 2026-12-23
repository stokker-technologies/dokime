/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Transient Suite Definition

/* === Modules === */

pub mod overcurrent;
pub mod overvoltage;
pub mod startup;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::plugin::Suite;

/* === Constants === */

pub const SUITE: &str = "obc.transient";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn suite() -> Suite {
    Suite {
        identifier: SUITE.into(),
        label: "OBC / Transient".into(),
        templates: vec![startup::template(), overcurrent::template(), overvoltage::template()],
        ..Suite::of::<()>()
    }
}

/* === Private Functions === */

/* === Tests === */
