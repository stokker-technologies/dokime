/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Steady-State Suite Definition

/* === Modules === */

pub mod single_phase;
pub mod three_phase;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::plugin::Suite;

/* === Constants === */

pub const SUITE: &str = "obc.steady_state";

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
        label: "OBC / Steady State".into(),
        templates: vec![single_phase::template(), three_phase::template()],
        ..Suite::of::<()>()
    }
}

/* === Private Functions === */

/* === Tests === */
