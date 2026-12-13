/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin-Level Manual Operation Catalog

/* === Modules === */

pub mod power;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::Result;
use dokime::operations::Operation;
use dokime::plugin::State;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Manual Charger's Operations and the Plugin-Lived State Behind Them.
pub fn catalog() -> Result<([Operation; 2], State)> {
    let manual = power::Manual::new()?;
    Ok((manual.operations(), State::new(manual)))
}

/* === Private Functions === */

/* === Tests === */
