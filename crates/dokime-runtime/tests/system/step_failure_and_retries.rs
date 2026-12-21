/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Step Failure and Retry Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::Termination;
use dokime_client_internal::ResultStatus;
use dokime_protocol::host::evidence::RecordsAppendRequest;
use dokime_protocol::model::origin::Kind;
use dokime_runtime::Host;
use dokime_storage::StatisticsRead;
use prost::Message;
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

/* === Tests === */

#[test]
fn step_failure_and_retries() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        tokio::time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            // Retry One Transient Failure and Exhaust Another Operation's Policy
            let root = super::support::tempdir()?;
            let host = Host::open(root.path(), super::support::settings(), super::support::service_settings()).await?;
            let entry = host.add_managed("execution", &super::support::execution_fixture()?, &[]).await?;
            for failures in [1, 2] {
                let origin =
                    host.materialize(&entry, "execution.execution.capture", super::support::parameters(17.0, failures, true)).await?;
                let cycle = host.start_cycle(vec![origin], "").await?;
                let execution = &cycle.executions[0];
                let prompt = host.next_prompt(execution).await?;
                super::support::answer(&host, execution, prompt)?;
                let result = cycle.wait().await?;
                let snapshot = &result.executions[0];
                let expected = if failures == 1 { Termination::Completed } else { Termination::Failed };
                assert_eq!(
                    snapshot.execution.termination,
                    expected as i32,
                    "Complete Retried Execution: {:?}",
                    snapshot
                        .evidence
                        .iter()
                        .filter(|evidence| evidence.kind.ends_with(":failure"))
                        .map(|evidence| (&evidence.kind, String::from_utf8_lossy(&evidence.payload)))
                        .collect::<Vec<_>>()
                );
                // Every Failure Entry Carries Its Reason, Including the Step's Own Failure.
                let recorded = snapshot.evidence.iter().filter(|evidence| evidence.kind.ends_with(":failure")).collect::<Vec<_>>();
                assert!(recorded.iter().all(|evidence| !evidence.payload.is_empty()));
                assert_eq!(recorded.iter().any(|evidence| evidence.kind == "step:failure"), failures == 2);
                assert_eq!(snapshot.logs()?.len(), 2);
                assert!(host.streams_closed(&snapshot.execution.identifier)?);
                let attempts = snapshot
                    .records("execution.execution.capture.attempt")
                    .into_iter()
                    .map(|evidence| {
                        let record = RecordsAppendRequest::decode(evidence.payload.as_slice())?;
                        super::support::Attempt::decode(record.payload.as_slice())
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                assert_eq!(attempts.iter().map(|attempt| attempt.attempt).collect::<Vec<_>>(), vec![1, 2]);
                let evidence = snapshot
                    .evidence
                    .iter()
                    .filter(|evidence| evidence.step == "execution.execution.capture.measure" && evidence.kind.starts_with("attempt:"))
                    .collect::<Vec<_>>();
                assert_eq!(
                    evidence
                        .iter()
                        .filter(|evidence| evidence.kind == "attempt:start")
                        .map(|evidence| evidence.attempt)
                        .collect::<Vec<_>>(),
                    vec![1, 2]
                );
                assert_eq!(evidence.iter().filter(|evidence| evidence.kind == "attempt:failed").count(), failures as usize);
                assert_eq!(result.counts.evaluated, 1);
                assert_eq!(result.counts.verdict, Some(if failures == 1 { ResultStatus::Passed } else { ResultStatus::Failed }));
                if failures == 1 {
                    let reads = snapshot.evidence.iter().filter(|evidence| evidence.kind == "read:statistics").collect::<Vec<_>>();
                    assert_eq!(reads.len(), 3);
                    let Some(Kind::PluginRun(run)) = snapshot.execution.origin.as_ref().unwrap().kind.as_ref() else { unreachable!() };
                    let operation = &run.test_case.as_ref().unwrap().criteria[0].operation;
                    assert!(reads.iter().all(|evidence| &evidence.operation == operation));
                    let read = StatisticsRead::decode(reads[0].payload.as_slice())?;
                    let repeated = StatisticsRead::decode(reads[1].payload.as_slice())?;
                    let mut latest = StatisticsRead::decode(reads[2].payload.as_slice())?;
                    assert_eq!((read.after, read.through), (repeated.after, repeated.through));
                    assert_eq!(read.response, repeated.response);
                    assert_eq!(repeated.request.as_ref().unwrap().at, read.response.as_ref().unwrap().resolved_at);
                    assert_eq!((latest.after, latest.through), (read.after, read.through));
                    let first_cut = read.response.as_ref().unwrap().resolved_at.as_ref().unwrap();
                    let latest_cut = latest.response.as_ref().unwrap().resolved_at.as_ref().unwrap();
                    assert_eq!(latest_cut.positions[0].history, first_cut.positions[0].history);
                    assert!(latest_cut.positions[0].sequence > first_cut.positions[0].sequence);
                    latest.response.as_mut().unwrap().resolved_at = Some(first_cut.clone());
                    assert_eq!(latest.response, read.response);
                    assert_eq!(read.request.as_ref().unwrap().step, "execution.execution.capture.measure");
                    let positions = snapshot
                        .samples
                        .iter()
                        .filter(|sample| snapshot.step_contains("execution.execution.capture.measure", sample.position))
                        .map(|sample| sample.position)
                        .collect::<Vec<_>>();
                    assert!(positions.iter().all(|position| (read.after + 1..=read.through).contains(position)));
                    assert_eq!(positions.last(), Some(&read.through));
                    assert_eq!(read.response.as_ref().unwrap().statistics.as_ref().unwrap().count, positions.len() as u64);
                    assert!(positions.len() < snapshot.samples.len());
                    let boundary = snapshot
                        .evidence
                        .iter()
                        .find(|evidence| evidence.kind == "step:start" && evidence.step == "execution.execution.capture.measure")
                        .unwrap();
                    assert!(
                        snapshot.samples.iter().any(|sample| sample.source_ns == boundary.source_ns && sample.position < boundary.position),
                        "Boundary ({}, {}), Samples {:?}",
                        boundary.position,
                        boundary.source_ns,
                        snapshot.samples.iter().map(|sample| (sample.position, sample.source_ns)).collect::<Vec<_>>()
                    );
                }
            }
            host.shutdown().await?;
            Ok::<(), Box<dyn Error>>(())
        })
        .await?
    }))
}
