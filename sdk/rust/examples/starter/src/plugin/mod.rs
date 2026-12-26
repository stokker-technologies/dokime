/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Compose the Starter Plugin

/* === Modules === */

pub mod operations;
pub mod suites;
pub mod temperature;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::{Plugin, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct ExamplePlugin;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn plugin() -> Result<Plugin> {
    Ok(Plugin {
        // The Plugin Identifier Owns Its Operations, Streams and Records; `dokime plugin new` Names It After the Project.
        identifier: "starter_project".into(),
        suites: vec![suites::capture::suite()?],
        operations: vec![operations::echo::operation()],
        ..Plugin::of::<ExamplePlugin>(env!("CARGO_PKG_VERSION"))
    })
}

/* === Private Functions === */

/* === Tests === */
