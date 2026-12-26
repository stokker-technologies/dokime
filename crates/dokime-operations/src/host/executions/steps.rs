/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Executions Steps

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;

// Third Party Imports
use harmos_protocol::model::{Failure, History, Position};
use prost::Message;

// Local Imports
use crate::host::{self, Context, execution_state};
use crate::{Error, Result};
use dokime_protocol::host::CriterionStatus;
use dokime_protocol::host::CriterionVerdict;
use dokime_protocol::host::Diagnostic;
use dokime_protocol::host::ExecutionCriterion;
use dokime_protocol::host::ExecutionStep;
use dokime_protocol::host::ExecutionsStepsRequest;
use dokime_protocol::host::ExecutionsStepsResponse;
use dokime_protocol::host::StepStatus;
use dokime_protocol::host::execution_outcome::Attribution;
use dokime_protocol::model::Criterion;
use dokime_storage::{Evidence, ExecutionCut, ExecutionState, Store};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Executions/Steps";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: ExecutionsStepsRequest) -> Result<ExecutionsStepsResponse> {
    host::complete(ID, context.settings.read_timeout, async {
        let store = context.host.store();
        let position = store.resource_value(&request.name, "progress", request.at.as_ref())?.resolved_at;
        let mut fixed = store.cut(&request.name)?;
        if position.sequence < fixed.frontier {
            // A Sealed Execution Was Still Open at Every Earlier Position.
            fixed.state = ExecutionState::Open;
            fixed.frontier = position.sequence;
        }
        response_at(&store, &fixed)
    })
    .await
}

/// Read each step through the kind index at the requested evidence cut.
pub fn response_at(store: &Store, fixed: &ExecutionCut) -> Result<ExecutionsStepsResponse> {
    let marked = store.evidence_of_kinds(
        &fixed.execution.identifier,
        &["step:start", "step:end", "step:failure", "step:cause", "step:stopped"],
        fixed.frontier,
    )?;
    let origin = fixed.execution.origin.as_ref().ok_or_else(|| Error::Invalid("List Execution Steps: Restore Its Frozen Origin".into()))?;
    let case = execution_state::case(origin)?;
    // Keep the first start and the most recent invocation's end and diagnostic.
    let mut marks = HashMap::<&str, (Option<i64>, Option<i64>, Option<&Evidence>)>::new();
    let mut causes = HashMap::<&str, &Evidence>::new();
    for entry in &marked {
        let mark = marks.entry(entry.step.as_str()).or_default();
        match entry.kind.as_str() {
            "step:start" => {
                *mark = (mark.0.or(Some(entry.receipt_ns)), None, None);
                causes.remove(entry.step.as_str());
            }
            "step:cause" => {
                causes.insert(entry.step.as_str(), entry);
            }
            "step:end" => mark.1 = Some(entry.receipt_ns),
            "step:failure" | "step:stopped" => mark.2 = Some(entry),
            _ => {}
        }
    }
    let mut steps = Vec::new();
    for (index, step) in case.steps.iter().enumerate() {
        let metadata =
            step.metadata.as_ref().ok_or_else(|| Error::Invalid("List Execution Steps: Restore Its Frozen Step Metadata".into()))?;
        let (started, finished, diagnostic) = marks.get(metadata.identifier.as_str()).copied().unwrap_or_default();
        let status = match (started, finished) {
            _ if diagnostic.is_some_and(|entry| entry.kind == "step:stopped") => StepStatus::Stopped,
            (_, Some(_)) if diagnostic.is_some() => StepStatus::Failed,
            (_, Some(_)) => StepStatus::Passed,
            (Some(_), None) if fixed.state == ExecutionState::Sealed => StepStatus::Stopped,
            (Some(_), None) => StepStatus::Running,
            (None, None) if fixed.state == ExecutionState::Sealed => StepStatus::Skipped,
            (None, None) => StepStatus::Pending,
        };
        let message = match diagnostic {
            Some(entry) => Some(String::from_utf8_lossy(&entry.payload).into_owned()),
            None if status == StepStatus::Stopped => match fixed.execution.outcome.as_ref().and_then(|o| o.attribution.as_ref()) {
                Some(Attribution::NotEvaluated(outcome)) => Some(outcome.reason.clone()),
                _ => None,
            },
            None => None,
        };
        let cause = causes.get(metadata.identifier.as_str()).map(|entry| Failure::decode(entry.payload.as_slice())).transpose()?;
        let cause = cause.unwrap_or_default();
        steps.push(ExecutionStep {
            step_id: metadata.identifier.clone(),
            metadata: step.metadata.clone(),
            ordinal: index as u64,
            status: status as i32,
            started_at: started.map(crate::host::projection::timestamp),
            finished_at: finished.map(crate::host::projection::timestamp),
            detail: message.map(|message| Diagnostic {
                message,
                classification: cause.classification,
                code: cause.code,
                ..Default::default()
            }),
        });
    }
    let criteria = criteria_at(store, fixed, &case.criteria)?;
    let position = Position {
        history: Some(History {
            store: store.identity().into(),
            epoch: fixed.execution.identifier.clone(),
        }),
        sequence: fixed.frontier,
    };
    Ok(ExecutionsStepsResponse {
        steps,
        criteria,
        resolved_at: Some(position),
    })
}

/* === Private Functions === */

/// Each Declared Criterion With Its Result Through the Cut, Read Through the Kind Index Alone.
fn criteria_at(store: &Store, fixed: &ExecutionCut, declared: &[Criterion]) -> Result<Vec<ExecutionCriterion>> {
    let marks = declared
        .iter()
        .map(|criterion| format!("criterion:{}", criterion.metadata.as_ref().map_or("", |metadata| &metadata.identifier)))
        .flat_map(|mark| [format!("{mark}:failure"), format!("{mark}:cause"), mark])
        .collect::<Vec<_>>();
    let kinds = marks.iter().map(String::as_str).collect::<Vec<_>>();
    let marked = store.evidence_of_kinds(&fixed.execution.identifier, &kinds, fixed.frontier)?;
    declared
        .iter()
        .zip(marks.as_chunks::<3>().0)
        .enumerate()
        .map(|(ordinal, (criterion, marks))| {
            let mut result = ExecutionCriterion {
                metadata: criterion.metadata.clone(),
                ordinal: ordinal as u64,
                ..Default::default()
            };
            let [failed, caused, judged] = marks;
            let status = match marked.iter().rev().find(|entry| [failed, judged].contains(&&entry.kind)) {
                Some(entry) if entry.kind == *failed => {
                    result.message = Some(String::from_utf8_lossy(&entry.payload).into_owned());
                    if let Some(cause) = marked.iter().rev().find(|entry| entry.kind == *caused) {
                        let cause = Failure::decode(cause.payload.as_slice())?;
                        (result.classification, result.code) = (cause.classification, cause.code);
                    }
                    CriterionStatus::Errored
                }
                Some(entry) => {
                    result.evaluated_at = Some(crate::host::projection::timestamp(entry.receipt_ns));
                    let verdict = CriterionVerdict::decode(entry.payload.as_slice())?;
                    result.checks = verdict.checks;
                    if verdict.passed { CriterionStatus::Passed } else { CriterionStatus::Failed }
                }
                None if fixed.state == ExecutionState::Sealed => CriterionStatus::NotEvaluated,
                None => CriterionStatus::Pending,
            };
            result.status = status as i32;
            Ok(result)
        })
        .collect()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::error::Error;

    use harmos_protocol::model::Classification;
    use prost::Message;

    use super::{Criterion, CriterionStatus, CriterionVerdict, ExecutionState, Failure, StepStatus, Store, response_at};
    use crate::host::executions::parameters;
    use dokime_protocol::host::ExecutionParameterSet;
    use dokime_protocol::model::{Metadata, Origin, PluginRun, Step, TestCase, Value, origin, value};
    use dokime_storage::{Evidence, Execution};

    #[tokio::test(flavor = "multi_thread")]
    async fn fixed_step_responses_exclude_later_step_evidence() -> Result<(), Box<dyn Error>> {
        // Create an Execution with Frozen Steps and Parameters
        let root = tempfile::tempdir()?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        let execution = Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::PluginRun(PluginRun {
                    plugin: "plugin".into(),
                    template: "template".into(),
                    digest: vec![1],
                    started_at: Some(Default::default()),
                    test_case: Some(TestCase {
                        steps: vec![Step {
                            metadata: Some(Metadata {
                                identifier: "measure".into(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }],
                        parameters: [("voltage".into(), Value { kind: Some(value::Kind::Integer(24)) })].into(),
                        ..Default::default()
                    }),
                })),
            }),
            ..Default::default()
        };
        store.create(&execution)?;
        let pending = store.cut(&execution.identifier)?;

        // Capture a Running Step Before Its Failure and Completion
        store
            .append(
                &execution.identifier,
                Evidence {
                    kind: "step:start".into(),
                    step: "measure".into(),
                    receipt_ns: 1_000_000_000,
                    ..Default::default()
                },
            )
            .await?;
        let running = store.cut(&execution.identifier)?;
        store
            .append(
                &execution.identifier,
                Evidence {
                    kind: "step:failure".into(),
                    step: "measure".into(),
                    payload: b"Measure: Connect the Load".to_vec(),
                    receipt_ns: 2_000_000_000,
                    ..Default::default()
                },
            )
            .await?;
        store
            .append(
                &execution.identifier,
                Evidence {
                    kind: "step:cause".into(),
                    step: "measure".into(),
                    payload: Failure {
                        code: "load_missing".into(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                    receipt_ns: 2_000_000_000,
                    ..Default::default()
                },
            )
            .await?;
        store
            .append(
                &execution.identifier,
                Evidence {
                    kind: "step:end".into(),
                    step: "measure".into(),
                    receipt_ns: 3_000_000_000,
                    ..Default::default()
                },
            )
            .await?;
        let failed = store.cut(&execution.identifier)?;

        // Read Every Response Through Its Selected Cut, Across Bounded Pages
        let pending_response = response_at(&store, &pending)?;
        let running_response = response_at(&store, &running)?;
        let failed_response = response_at(&store, &failed)?;
        assert_eq!(pending_response.steps[0].status, StepStatus::Pending as i32);
        assert!(pending_response.steps[0].started_at.is_none());
        assert_eq!(running_response.steps[0].status, StepStatus::Running as i32);
        assert!(running_response.steps[0].started_at.is_some());
        assert!(running_response.steps[0].finished_at.is_none());
        assert_eq!(running_response.resolved_at.as_ref().unwrap().sequence, running.frontier);
        assert_eq!(failed_response.steps[0].status, StepStatus::Failed as i32);
        assert!(failed_response.steps[0].finished_at.is_some());
        let detail = failed_response.steps[0].detail.as_ref().unwrap();
        assert_eq!((detail.message.as_str(), detail.code.as_str()), ("Measure: Connect the Load", "load_missing"));

        // Recovery seals an unfinished step with the host's interruption reason.
        let mut recovered = running.clone();
        recovered.state = ExecutionState::Sealed;
        recovered.execution.outcome.get_or_insert_default().attribution =
            Some(super::Attribution::NotEvaluated(dokime_protocol::host::UnevaluatedOutcome {
                termination: dokime_protocol::model::Termination::Interrupted as i32,
                reason: "Host Restarted During Execution".into(),
            }));
        let stopped = response_at(&store, &recovered)?;
        assert_eq!(stopped.steps[0].status(), StepStatus::Stopped);
        assert_eq!(stopped.steps[0].detail.as_ref().unwrap().message, "Host Restarted During Execution");

        // Preserve the Frozen Parameter Contract at the Same Evidence Cut
        let inputs = parameters::response_at(&store, &running, ExecutionParameterSet::Inputs as i32)?;
        let outputs = parameters::response_at(&store, &running, ExecutionParameterSet::Outputs as i32)?;
        assert_eq!(
            inputs.parameters[0].value,
            execution.origin.as_ref().and_then(|origin| match origin.kind.as_ref() {
                Some(origin::Kind::PluginRun(run)) => run.test_case.as_ref()?.parameters.get("voltage").cloned(),
                _ => None,
            })
        );
        assert_eq!(inputs.resolved_at, running_response.resolved_at);
        assert!(outputs.parameters.is_empty());
        assert!(parameters::response_at(&store, &running, ExecutionParameterSet::Unspecified as i32).is_err());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn criteria_read_their_results_at_the_selected_cut() -> Result<(), Box<dyn Error>> {
        // Create an Execution Whose Case Declares Four Criteria
        let root = tempfile::tempdir()?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        let declared = ["level", "noise", "drift", "later"].map(|identifier| Criterion {
            metadata: Some(Metadata {
                identifier: identifier.into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let run = PluginRun {
            plugin: "plugin".into(),
            template: "template".into(),
            digest: vec![1],
            started_at: Some(Default::default()),
            test_case: Some(TestCase {
                criteria: declared.into(),
                ..Default::default()
            }),
        };
        let execution = Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin { kind: Some(origin::Kind::PluginRun(run)) }),
            ..Default::default()
        };
        store.create(&execution)?;
        let pending = store.cut(&execution.identifier)?;

        // One Passes, One Fails and One Raises an Error Before the Run Ends
        let cause = Failure {
            classification: Classification::Permanent as i32,
            code: "no_reference".into(),
            ..Default::default()
        };
        let results = [
            ("criterion:level", CriterionVerdict { passed: true, checks: Vec::new() }.encode_to_vec()),
            ("criterion:noise", CriterionVerdict { passed: false, checks: Vec::new() }.encode_to_vec()),
            ("criterion:drift:failure", b"Evaluate Drift: Connect the Reference".to_vec()),
            ("criterion:drift:cause", cause.encode_to_vec()),
        ];
        for (second, (kind, payload)) in (1..).zip(results) {
            let evidence = Evidence {
                kind: kind.into(),
                payload,
                receipt_ns: second * 1_000_000_000,
                ..Default::default()
            };
            store.append(&execution.identifier, evidence).await?;
        }
        let evaluated = store.cut(&execution.identifier)?;
        let mut sealed = store.cut(&execution.identifier)?;
        sealed.state = ExecutionState::Sealed;

        // Each Cut Keeps the Results It Had, in Declared Order
        let statuses = |cut| -> crate::Result<Vec<_>> {
            Ok(response_at(&store, cut)?.criteria.iter().map(|criterion| (criterion.ordinal, criterion.status())).collect())
        };
        use CriterionStatus::{Errored, Failed, NotEvaluated, Passed, Pending};
        assert_eq!(statuses(&pending)?, [(0, Pending), (1, Pending), (2, Pending), (3, Pending)]);
        assert_eq!(statuses(&evaluated)?, [(0, Passed), (1, Failed), (2, Errored), (3, Pending)]);
        assert_eq!(statuses(&sealed)?, [(0, Passed), (1, Failed), (2, Errored), (3, NotEvaluated)]);

        // A Result Carries Its Time, an Error Its Message
        let criteria = response_at(&store, &evaluated)?.criteria;
        assert_eq!(criteria[1].evaluated_at.as_ref().map(|at| at.seconds), Some(2));
        assert_eq!(criteria[2].message(), "Evaluate Drift: Connect the Reference");
        assert_eq!((criteria[2].classification(), criteria[2].code.as_str()), (Classification::Permanent, "no_reference"));
        assert!(criteria[2].evaluated_at.is_none());
        Ok(())
    }
}

crate::native::unary!(ExecutionsStepsRequest, ExecutionsStepsResponse, context, "dokime.host.v1", "Executions", "Steps");
