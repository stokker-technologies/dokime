/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Onboard Charger Validation on a Simulated Testbench

/* === Modules === */

pub mod device;
pub mod operations;
pub mod prompts;
pub mod records;
pub mod settings;
pub mod streams;
pub mod suites;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::plugin::Plugin;
use dokime::{Declarations, Result};
use suites::benchmark;
use suites::soak;

/* === Constants === */

pub const IDENTIFIER: &str = "obc";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Compose the Plugin-Level Catalogs and the Execution-Owned Templates.
pub fn plugin() -> Result<Plugin> {
    let (operations, state) = operations::catalog()?;
    Ok(Plugin {
        identifier: IDENTIFIER.into(),
        label: "Onboard Charger".into(),
        observers: benchmark::streams::observers().chain(soak::observers()).collect(),
        records: soak::records().into(),
        suites: suites::catalog().into(),
        operations: operations.into(),
        state,
        settings: settings::catalog().into(),
        ..Plugin::of::<()>(env!("CARGO_PKG_VERSION"))
    })
}

/// The Frozen Catalog the Host Admits, Without Opening a Socket.
pub fn declarations() -> Result<Declarations> {
    plugin()?.declarations()
}

/* === Private Functions === */

/* === Tests === */
