/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

mod capabilities;
mod clock;
mod dispatch;
mod documents;
mod error;
mod execution;
mod execution_manager;
mod host;
mod plugin;
pub mod process;
mod prompts;
mod run_control;
pub mod services;

/// What a Host Root Holds: Identity, Settings, Plugins and Logs That Outlive the Evidence Folder.
pub mod layout {
    pub use crate::host::plugin_folder::FOLDER as PLUGINS;
    pub use dokime_storage::settings::FILE as SETTINGS;
    pub use dokime_storage::{DATABASE, EVIDENCE, IDENTITY};

    pub const LOGS: &str = "logs";
    /// Everything a Storage Reset Keeps; the Rest of the Root Is Evidence.
    pub const KEPT: [&str; 4] = [IDENTITY, SETTINGS, PLUGINS, LOGS];
}
mod streams;

/* === Re-Exports === */

pub use capabilities::ExecutionCapabilities;
pub use clock::{ControlledClock, SchedulerClock};
pub use dokime_operations::host::credentials;
pub use dokime_operations::host::credentials::CredentialNamespace;
pub use dokime_operations::host::files::captures::CaptureSettings;
pub use dokime_storage::{StorageSettings, storage_defaults};
pub use error::Error;
pub use execution::{Cycle, CycleResult, RunState};
pub use host::{Host, HostSettings};
pub use plugin::{
    INTERVAL_LAG, INTERVAL_WINDOW, PLUGIN_LOAD, PLUGINS_TIMEOUT, PlacementSettings, PluginProcess, STOP_GRACE, await_plugin_ready,
    describe_plugin, plugin_settings,
};

/* === Imports === */

// Standard Library Imports
use std::result;

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

pub type Result<T> = result::Result<T, Error>;

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
