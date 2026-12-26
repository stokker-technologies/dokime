/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// SPDX-License-Identifier: Apache-2.0

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::Termination;
use dokime::Value;
use dokime_client_internal::ResultStatus;
use dokime_protocol::host::PromptsCreateResponse;
use dokime_protocol::model::value;
use dokime_runtime::Host;
use dokime_runtime::PluginProcess;
use dokime_storage::ExecutionState;
use dokime_storage::OutcomeCounts;
use std::collections::HashMap;
use std::error::Error;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Run the Rust Reference, Then One Language's Plugin at Each Placement, and Compare Their Sealed Evidence.
fn matches_rust(language: &'static str, placements: &'static [bool]) -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async move {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            let mut reference = None;
            for placement in [None].into_iter().chain(placements.iter().copied().map(Some)) {
                let root = super::support::tempdir()?;
                let host = Host::open(root.path(), super::support::settings(), super::support::service_settings()).await?;
                let mut remote = None;
                let mut python = None;
                let entry = match placement {
                    None => host.add_managed("thermal", &super::support::thermal_fixture()?, &[]).await?,
                    Some(_) if language == "python" => {
                        let child = super::support::PythonPlugin::start().await?;
                        let entry = host.add_remote("thermal", &child.url).await?;
                        python = Some(child);
                        entry
                    }
                    Some(true) => {
                        // A Bundle Carries the Libraries and Settings Beside Its Executable
                        let executable = super::support::language_fixture(language)?;
                        let folder = executable.parent().ok_or("Bundle Fixture: Select Its Artifact Folder")?;
                        let mut assets = Vec::new();
                        for entry in std::fs::read_dir(folder)? {
                            let path = entry?.path();
                            let library = path.extension().is_some_and(|extension| extension == "dll" || extension == "so");
                            if path.is_file() && path != executable && (language == "csharp" || library) {
                                assets.push(path);
                            }
                        }
                        host.add_managed("thermal", &executable, &assets).await?
                    }
                    Some(false) => {
                        let executable = super::support::language_fixture(language)?;
                        let child = PluginProcess::start(&executable, true, &super::support::settings().placement).await?;
                        let entry = host.add_remote("thermal", child.endpoint()).await?;
                        remote = Some(child);
                        entry
                    }
                };

                // Materialize the Complete Frozen Case and Await the Door Event
                let parameters = HashMap::from([("limit".into(), Value { kind: Some(value::Kind::Number(85.0)) })]);
                let origin = host.materialize(&entry, "thermal.thermal.cycle", parameters).await?;
                let cycle = host.start_cycle(vec![origin], "").await?;
                let execution = cycle.executions[0].clone();
                let prompt = host.next_prompt(&execution).await?;
                host.answer(
                    &execution,
                    PromptsCreateResponse {
                        prompt: prompt.prompt,
                        choice: "Yes".into(),
                        accepted: true,
                        ..Default::default()
                    },
                )?;
                let result = cycle.wait().await?;
                let snapshot = result.executions[0].clone();
                assert_eq!(snapshot.state, ExecutionState::Sealed);
                assert_eq!(
                    snapshot.execution.termination,
                    Termination::Completed as i32,
                    "Execution Outcome: {:?}",
                    snapshot.execution.outcome
                );
                assert_eq!(
                    result.counts,
                    OutcomeCounts {
                        evaluated: 1,
                        not_evaluated: 0,
                        declared: 0,
                        verdict: Some(ResultStatus::Passed)
                    }
                );
                assert_eq!(snapshot.samples.len(), 2505);
                assert_eq!(
                    snapshot
                        .samples
                        .iter()
                        .filter(|sample| sample.stream == "thermal.temperature")
                        .map(|sample| sample.source_ns)
                        .collect::<Vec<_>>(),
                    vec![1_000_000_000, 2_000_000_000]
                );
                assert_eq!(snapshot.records("thermal.door").len(), 1);
                assert!(host.streams_closed(&execution)?);
                super::support::thermal::frozen_record_schema_decodes_door(&snapshot);
                if let Some(expected) = &reference {
                    super::support::thermal::equivalent(expected, &snapshot);
                } else {
                    reference = Some(snapshot.clone());
                }

                // Reopen the Sealed Evidence After Removing Every Live Plugin
                host.remove_plugin(&entry).await?;
                host.shutdown().await?;
                if let Some(mut child) = remote {
                    child.close().await?;
                }
                if let Some(child) = python {
                    child.close().await?;
                }
                drop(host);
                let reopened = Host::open(root.path(), super::support::settings(), super::support::service_settings()).await?;
                assert_eq!(reopened.execution(&execution)?, snapshot);
                reopened.shutdown().await?;
            }
            Ok(())
        })
        .await?
    }))
}

/* === Tests === */

#[test]
fn cpp_plugin_matches_rust_thermal_evidence() -> Result<(), Box<dyn Error>> {
    matches_rust("cpp", &[false, true])
}

#[test]
fn csharp_plugin_matches_rust_thermal_evidence() -> Result<(), Box<dyn Error>> {
    matches_rust("csharp", &[false, true])
}

#[test]
fn python_plugin_matches_rust_thermal_evidence() -> Result<(), Box<dyn Error>> {
    matches_rust("python", &[false])
}
