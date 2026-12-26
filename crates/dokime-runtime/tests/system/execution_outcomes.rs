/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Outcome Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::Import;
use dokime::Origin;
use dokime::Termination;
use dokime_client_internal::Client;
use dokime_client_internal::DeclaredOutcome;
use dokime_client_internal::ExecutionOutcome;
use dokime_client_internal::ExecutionSelection;
use dokime_client_internal::ResultStatus;
use dokime_protocol::host::execution_outcome;
use dokime_protocol::model::origin;
use dokime_runtime::Host;
use dokime_runtime::PluginProcess;
use dokime_storage::Execution;
use dokime_storage::OutcomeCounts;
use std::error::Error;
use tonic::transport::Endpoint;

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

#[test]
fn execution_outcomes() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Materialize an Evaluated and a Criterion-Free Execution
            let root = super::support::tempdir()?;
            let settings = super::support::settings();
            let executable = super::support::execution_fixture()?;
            let host = Host::open(root.path(), settings.clone(), super::support::service_settings()).await?;
            let mut plugin = PluginProcess::start(&executable, true, &settings.placement).await?;
            let entry = host.add_remote("execution", plugin.endpoint()).await?;
            let stale = host.materialize(&entry, "execution.execution.capture", super::support::parameters(8.0, 0, true)).await?;
            let unevaluated = host.materialize(&entry, "execution.execution.capture", super::support::parameters(9.0, 0, false)).await?;
            let cycle = host.start_cycle(vec![stale.clone(), unevaluated], "").await?;
            let (cycle_identifier, cycle_executions) = (cycle.identifier.clone(), cycle.executions.clone());
            for execution in &cycle.executions {
                let prompt = host.next_prompt(execution).await?;
                super::support::answer(&host, execution, prompt)?;
            }
            let result = cycle.wait().await?;
            assert_eq!(
                result.counts,
                OutcomeCounts {
                    evaluated: 1,
                    not_evaluated: 1,
                    declared: 0,
                    verdict: Some(ResultStatus::Passed)
                },
                "Evaluate Execution Outcomes: {:?}",
                result
                    .executions
                    .iter()
                    .flat_map(|snapshot| &snapshot.evidence)
                    .filter(|evidence| evidence.kind.ends_with(":failure"))
                    .map(|evidence| (&evidence.kind, String::from_utf8_lossy(&evidence.payload)))
                    .collect::<Vec<_>>()
            );
            assert!(matches!(
                result.executions[1].execution.outcome.as_ref().unwrap().attribution,
                Some(execution_outcome::Attribution::NotEvaluated(_))
            ));

            // Count Declared Outcomes Without Letting Them Set the Cycle Verdict
            let declared = ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::Declared(DeclaredOutcome {
                    status: ResultStatus::Failed as i32,
                    importer: "sample.importer".into(),
                    ..Default::default()
                })),
            };
            let store = host.store();
            store.create(&Execution {
                identifier: "declared".into(),
                cycle: cycle_identifier.clone(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import {
                        importer: "sample.importer".into(),
                        ..Default::default()
                    })),
                }),
                ..Default::default()
            })?;
            store.close("declared", Termination::Completed, declared.clone()).await?;
            store.seal("declared", Default::default())?;
            let mut outcomes = result.executions.iter().map(|snapshot| snapshot.execution.outcome.as_ref().unwrap()).collect::<Vec<_>>();
            outcomes.push(&declared);
            assert_eq!(
                OutcomeCounts::from_outcomes(outcomes),
                OutcomeCounts {
                    evaluated: 1,
                    not_evaluated: 1,
                    declared: 1,
                    verdict: Some(ResultStatus::Passed)
                }
            );
            assert_eq!(
                host.cycle_counts(&cycle_identifier)?,
                OutcomeCounts {
                    evaluated: 1,
                    not_evaluated: 1,
                    declared: 1,
                    verdict: Some(ResultStatus::Passed)
                }
            );
            assert_eq!(OutcomeCounts::from_outcomes([&declared]).verdict, None);
            assert_eq!(OutcomeCounts::from_outcomes([result.executions[1].execution.outcome.as_ref().unwrap()]).verdict, None);
            assert_eq!(OutcomeCounts::from_outcomes([]).verdict, None);

            // Replace the Catalog and Rematerialize Instead of Reusing the Stale Case
            host.remove_plugin(&entry).await?;
            plugin.close().await?;
            let mut revised = PluginProcess::start_with_environment(
                &executable,
                true,
                &settings.placement,
                &[("DOKIME_EXECUTION_REVISION".into(), "2".into())],
            )
            .await?;
            let entry = host.add_remote("execution", revised.endpoint()).await?;
            let cycle = host.start_cycle(vec![stale.clone()], "").await?;
            let prompt = host.next_prompt(&cycle.executions[0]).await?;
            super::support::answer(&host, &cycle.executions[0], prompt)?;
            let result = cycle.wait().await?;
            let Some(origin::Kind::PluginRun(current)) = result.executions[0].execution.origin.as_ref().unwrap().kind.as_ref() else {
                panic!("PluginRun")
            };
            let Some(origin::Kind::PluginRun(previous)) = stale.kind.as_ref() else { panic!("PluginRun") };
            assert_ne!(current.digest, previous.digest);
            assert_eq!(current.digest, host.description(&entry)?.declarations.unwrap().digest);
            assert_eq!(current.test_case.as_ref().unwrap().steps.len(), 2);
            assert_eq!(previous.test_case.as_ref().unwrap().steps.len(), 3);
            assert!(!result.executions[0].evidence.iter().any(|evidence| evidence.step == "execution.execution.capture.tail"));

            // Its Criterion Judges Nothing, Which Is an Error, Not a Failed Limit
            let failure = "criterion:execution.execution.capture.own_measurements:failure";
            let failure = result.executions[0].evidence.iter().find(|evidence| evidence.kind == failure).ok_or("Refuse No Checks")?;
            assert!(String::from_utf8_lossy(&failure.payload).contains("Criterion Own Measurements: Return at Least One Check"));
            assert_eq!(result.executions[0].execution.termination, Termination::Failed as i32);

            // Refuse to Run an Edited Case, Which Its Materializer No Longer Builds
            let mut edited = result.executions[0].execution.origin.clone().unwrap();
            let Some(origin::Kind::PluginRun(run)) = edited.kind.as_mut() else { unreachable!() };
            run.test_case.as_mut().unwrap().steps[0].metadata.as_mut().unwrap().label = "Edited".into();
            let refused = host.start_cycle(vec![edited], "").await?.wait().await?;
            let failures = refused.executions[0].evidence.iter().filter(|evidence| evidence.kind.ends_with(":failure"));
            let failures = failures.map(|evidence| String::from_utf8_lossy(&evidence.payload)).collect::<Vec<_>>();
            assert!(failures.iter().any(|failure| failure.contains("Create the Case Again")), "{failures:?}");

            // Refuse a Failed Rematerialization Without Creating Execution Evidence
            let before = host.executions()?;
            let mut invalid = stale;
            let Some(origin::Kind::PluginRun(run)) = invalid.kind.as_mut() else { unreachable!() };
            run.test_case.as_mut().unwrap().parameters = super::support::parameters(8.0, u32::MAX, true);
            assert!(host.start_cycle(vec![invalid], "").await.is_err());
            assert_eq!(host.executions()?, before);
            host.shutdown().await?;

            // Read Mixed Attributions and Counts Through the Client Services Once the Root Is Released
            let process = super::client_runs_thermal_suite_over_grpc::HostProcess::start(root.path()).await?;

            let page =
                Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, super::support::client_settings())?
                    .executions
                    .clone()
                    .list(
                        String::new(),
                        ExecutionSelection {
                            cycle_ids: vec![cycle_identifier.clone()],
                            ..Default::default()
                        },
                        Default::default(),
                        Default::default(),
                    )
                    .await?;
            let counts = page.outcome_counts.unwrap();
            assert_eq!((counts.evaluated_count, counts.not_evaluated_count, counts.declared_count), (1, 1, 1));
            assert_eq!(counts.result_status, Some(ResultStatus::Passed as i32));
            assert!(page.executions.iter().any(|row| matches!(
                row.outcome.as_ref().and_then(|outcome| outcome.attribution.as_ref()),
                Some(execution_outcome::Attribution::Declared(_))
            )));

            // Each Check Is Read Back With Its Limits and the Verdict the Host Gave It
            let client =
                Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, super::support::client_settings())?;
            let judged = client.executions.steps(cycle_executions[0].clone()).await?.criteria.remove(0).checks;
            let labels = judged.iter().filter_map(|judged| judged.check.as_ref()).map(|check| check.label.as_str()).collect::<Vec<_>>();
            assert_eq!(labels, ["Samples", "Lowest Value", "Highest Value", "Attempt Recorded"]);
            assert!(judged.iter().all(|judged| judged.passed));
            assert_eq!(judged[1].check.as_ref().unwrap().min, Some(8.0.into()));

            for row in &page.executions {
                let detail =
                    Client::from_channel(Endpoint::from_shared(process.url.clone())?.connect().await?, super::support::client_settings())?
                        .executions
                        .clone()
                        .get(row.summary.as_ref().unwrap().execution_id.clone())
                        .await?
                        .execution
                        .unwrap();
                assert_eq!(detail.cycle_counts.as_ref(), Some(&counts));
                assert_eq!(detail.summary.as_ref(), row.summary.as_ref());
                assert!(detail.controls.as_ref().unwrap().can_inspect);
            }
            process.close().await?;
            revised.close().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
