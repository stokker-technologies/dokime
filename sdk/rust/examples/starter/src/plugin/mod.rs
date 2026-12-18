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
use dokime::plugin::{PluginStream, Record};
use dokime::{Plugin, Result};
use temperature::Temperature;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct ExamplePlugin;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn confirmation() -> Record<bool> {
    Record::new("confirmation", "Confirmation")
}

pub fn plugin() -> Result<Plugin> {
    Ok(Plugin {
        // The Plugin Identifier Owns Its Operations, Streams and Records; `dokime plugin new` Names It After the Project.
        id: "starter_project".into(),
        records: vec![confirmation().into()],
        streams: vec![PluginStream::observer::<Temperature>()],
        suites: vec![suites::capture::suite()?],
        operations: vec![operations::echo::operation()],
        ..Plugin::of::<ExamplePlugin>(env!("CARGO_PKG_VERSION"))
    })
}

/* === Private Functions === */

/* === Tests === */
