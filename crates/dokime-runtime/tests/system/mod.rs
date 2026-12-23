/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host Stories

/* === Modules === */

mod assistant_runs_a_test;
mod client_answers_operator_prompts;
mod client_browses_catalog;
mod client_browses_sealed_history;
mod client_cancels_managed_installation;
mod client_collects_backend_diagnostics;
mod client_controls_execution_lifecycle;
mod client_downloads_execution_report;
mod client_edits_settings;
mod client_installs_and_removes_managed_plugins;
mod client_manages_plugin_entries;
mod client_manages_secret_storage;
mod client_observes_revisioned_progress;
mod client_observes_revisioned_traceability;
mod client_observes_runtime_state;
mod client_pairs_and_rotates_remote_access;
mod client_plans_parameter_selections;
mod client_reads_appearance;
mod client_reads_default_traceability;
mod client_reads_interrupted_execution;
mod client_reads_runtime;
mod client_reuses_frozen_schemas;
mod client_runs_packaged_obc_plugin;
mod client_runs_template_in_one_call;
mod client_runs_thermal_suite_over_grpc;
mod client_selects_project_files;
mod client_transfers_execution_content;
mod client_upgrades_managed_plugin_with_streams;
mod cpp_plugin_matches_rust_thermal_evidence;
mod credentials_leave_with_discarded_roots;
mod csharp_plugin_matches_rust_thermal_evidence;
mod cycle_seal_retains_evidence;
mod documents_and_reports;
mod execution_capabilities;
mod execution_isolation;
mod execution_outcomes;
mod failed_worker_settles_its_samples;
mod hosts_sync_through_a_shared_store;
mod initialization_cleanup;
mod installation_plugins;
mod manager_lifecycles;
#[cfg(target_os = "windows")]
mod owned_processes;
mod peer_stream_capture;
mod plugin_captures_device_files;
mod plugin_composes_its_own_settings_page;
mod plugin_reads_only_declared_secrets;
mod process_interruption;
mod publication_boundaries;
mod python_client_runs_thermal_suite_over_grpc;
mod python_plugin_matches_rust_thermal_evidence;
mod step_failure_and_retries;
mod stopping_a_thermal_step_runs_cleanup;
mod storage_root_admission;
mod testers_sync_through_microsoft_fabric;
mod thermal_suite_survives_host_restart;
mod window_lag_recovers;
mod window_overflow_names_its_stream;
mod window_setting_overrides_host_window;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::support;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
