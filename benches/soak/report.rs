/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Self-Contained HTML Report of One Soak: Growth Rates, Finalization Phases and a Chart per Measure

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use serde_json::{Value, json};

// Local Imports
use super::{DISTANCE_HZ, Sample, TELEMETRY_HZ};

/* === Constants === */

const COLUMNS: [&str; 36] = [
    "elapsed_s",
    "host_resident",
    "host_private",
    "host_handles",
    "host_threads",
    "plugin_resident",
    "plugin_private",
    "plugin_handles",
    "plugin_threads",
    "storage_bytes",
    "storage_files",
    "device_files",
    "telemetry_rows",
    "distance_rows",
    "connection_records",
    "log_matches",
    "health_events",
    "refresh_live_ms",
    "refresh_all_ms",
    "statistics_distance_ms",
    "statistics_telemetry_ms",
    "records_ms",
    "execution_ms",
    "telemetry_lag_s",
    "distance_lag_s",
    "database_bytes",
    "wal_bytes",
    "retained_views",
    "document_ms",
    "document_frames",
    "steps_ms",
    "fabric_resident",
    "fabric_private",
    "sync_pushed",
    "sync_pulled",
    "sync_failed",
];

const PAGE: &str = include_str!("report.html");

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Fixed Columns, Then One Whole-Run Refresh Column per Plot.
pub fn columns(plots: &[String]) -> Vec<String> {
    COLUMNS.iter().map(|name| (*name).to_owned()).chain(plots.iter().map(|plot| format!("plot:{plot}"))).collect()
}

pub fn row(sample: &Sample) -> Vec<f64> {
    // Rows Arrive From the Execution's Start, Shortly After the Driver's; Lag Is How Far Ingestion Trails Wall Time.
    let lag = |rows: u64, hz: f64| (sample.elapsed_s - rows as f64 / hz).max(0.0);
    [
        sample.elapsed_s,
        sample.host.resident as f64,
        sample.host.private as f64,
        sample.host.handles as f64,
        sample.host.threads as f64,
        sample.plugin.resident as f64,
        sample.plugin.private as f64,
        sample.plugin.handles as f64,
        sample.plugin.threads as f64,
        sample.storage_bytes as f64,
        sample.storage_files as f64,
        sample.device_files as f64,
        sample.telemetry_rows as f64,
        sample.distance_rows as f64,
        sample.connection_records as f64,
        sample.log_matches as f64,
        sample.health_events as f64,
        sample.refresh_live_ms,
        sample.refresh_all_ms,
        sample.statistics_distance_ms,
        sample.statistics_telemetry_ms,
        sample.records_ms,
        sample.execution_ms,
        lag(sample.telemetry_rows, TELEMETRY_HZ),
        lag(sample.distance_rows, DISTANCE_HZ),
        sample.database_bytes as f64,
        sample.wal_bytes as f64,
        sample.retained_views as f64,
        sample.document_ms,
        sample.document_frames as f64,
        sample.steps_ms,
        sample.fabric.resident as f64,
        sample.fabric.private as f64,
        sample.sync_pushed as f64,
        sample.sync_pulled as f64,
        f64::from(u8::from(sample.sync_failed)),
    ]
    .into_iter()
    .chain(sample.plots.iter().copied())
    .collect()
}

pub fn html(columns: &[String], samples: &[Sample], summary: &Value) -> String {
    let rows = samples.iter().map(row).collect::<Vec<_>>();
    let columns = columns
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), json!(rows.iter().map(|row| row.get(index).copied()).collect::<Vec<_>>())))
        .collect::<serde_json::Map<_, _>>();
    let data = json!({ "columns": columns, "summary": summary });
    PAGE.replace("/*DATA*/null", &data.to_string())
}

/* === Private Functions === */

/* === Tests === */
