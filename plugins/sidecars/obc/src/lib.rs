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
use streams::measurement::MeasurementObserver;
use suites::benchmark::{self, exact_values::MeterObserver, observers::ComputationObserver, plots::SurveyObserver};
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
    let plugin = Plugin::of::<()>(env!("CARGO_PKG_VERSION"))
        .identifier(IDENTIFIER)
        .observer::<MeasurementObserver>()
        .observer::<SurveyObserver>()
        .window_observer::<MeterObserver>()
        .window_observer::<ComputationObserver>();
    let mut plugin = soak::observers(benchmark::streams::observers(plugin));
    for suite in suites::catalog() {
        plugin = plugin.suite(suite);
    }
    let mut plugin = operations::catalog(plugin)?;
    for setting in settings::catalog() {
        plugin = plugin.setting(setting);
    }
    Ok(plugin)
}

/// The Frozen Catalog the Host Admits, Without Opening a Socket.
pub fn declarations() -> Result<Declarations> {
    plugin()?.declarations()
}

/* === Private Functions === */

/* === Tests === */
