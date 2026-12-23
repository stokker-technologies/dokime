/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Durable Execution Evidence

/* === Modules === */

pub mod archive;
mod attached;
mod backend;
mod client_reads;
mod content;
mod content_name;
mod cycles;
mod document_values;
pub mod earlier;
mod error;
mod evidence_positions;
mod execution;
mod expressions;
mod frozen;
mod gate;
mod history;
mod import;
mod ipc;
mod live_series;
mod outcome;
pub mod persisted;
mod plot_kinds;
mod plot_selection;
pub mod plot_statistics;
mod plot_windows;
mod query;
mod records;
mod resource_values;
mod scalar;
mod seal;
mod serial;
pub mod settings;
mod spectrum;
mod store;
mod stream_windows;
mod telemetry;

/* === Re-Exports === */

pub use attached::Attached;
pub use backend::{Backend, BackendLease};
pub use client_reads::EvidenceOwner;
pub use content::{ArchivedContent, ArchivedNativeFile, CONTENT_CHUNK_BYTES, StoredArtifact};
pub use content_name::is_relative_path;
pub use error::Error;
pub use execution::{CycleRow, Evidence, Execution, ExecutionSnapshot, ExecutionState, Sample};
pub use frozen::{FrozenCatalog, frozen_schemas};
pub use import::{Imported, ImportedArtifact};
pub use outcome::OutcomeCounts;
pub use plot_kinds::{CartesianRead, KindWindow, PathSummary, SummarizedRead};
pub use plot_selection::{PlotGroup, PlotSelection};
pub use plot_windows::{HistogramRead, TimeSummary, default_bins};
pub use query::{ExecutionCut, StatisticsRead};
pub use resource_values::ResourceValue;
pub use spectrum::Spectrum;
pub use store::{CREDENTIALS, DATABASE, EVIDENCE, HOST_ENTRIES, IDENTITY, LEASE, LOGS, PLUGINS, ReadCancellation, Store, Tally};
pub use stream_windows::{NumericBin, NumericWindow, SampleWindow};
pub use telemetry::{
    BatchSelection, Columns,
    config::{PreviewSettings, StorageSettings, storage_defaults},
};

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

pub type Result<T> = std::result::Result<T, Error>;

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
