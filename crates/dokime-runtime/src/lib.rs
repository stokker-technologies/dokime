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
pub mod paths;
mod plugin;
pub mod policy;
pub mod process;
mod prompts;
mod run_control;
pub mod services;

/// What a Host Root Holds: Identity, Settings, Plugins and Logs That Outlive the Evidence Folder.
pub mod layout {
    pub use dokime_storage::settings::FILE as SETTINGS;
    pub use dokime_storage::{CREDENTIALS, DATABASE, EVIDENCE, IDENTITY, LOGS, PLUGINS};

    /// Everything a Storage Reset Keeps; the Rest of the Root Is Evidence.
    pub const KEPT: &[&str] = &[
        IDENTITY,
        SETTINGS,
        PLUGINS,
        LOGS,
        #[cfg(debug_assertions)]
        CREDENTIALS,
    ];
}
mod streams;

/* === Re-Exports === */

pub use capabilities::ExecutionCapabilities;
pub use clock::{ControlledClock, SchedulerClock};
pub use dokime_operations::host::credentials;
pub use dokime_operations::host::credentials::CredentialNamespace;
pub use dokime_operations::host::files::captures::CaptureSettings;
pub use dokime_storage::{StorageSettings, is_relative_path, storage_defaults};
pub use error::{Error, failure_text, status_failure};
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
