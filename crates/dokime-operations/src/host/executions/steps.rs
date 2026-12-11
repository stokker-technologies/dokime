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
use harmos_protocol::model::{History, Position};

// Local Imports
use crate::host::{self, Context, execution_state};
use crate::{Error, Result};
use dokime_protocol::host::ExecutionStep;
use dokime_protocol::host::ExecutionsStepsRequest;
use dokime_protocol::host::ExecutionsStepsResponse;
use dokime_protocol::host::StepStatus;
use dokime_storage::{ExecutionCut, ExecutionState, Store};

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
        fixed.frontier = position.sequence;
        response_at(&store, &fixed)
    })
    .await
}

/// Steps Read Only Their Start, End and Failure Marks Through the Kind Index, Never the Execution's Whole Evidence.
pub fn response_at(store: &Store, fixed: &ExecutionCut) -> Result<ExecutionsStepsResponse> {
    let marked = store.evidence_of_kinds(&fixed.execution.identifier, &["step:start", "step:end", "step:failure"], fixed.frontier)?;
    let origin = fixed.execution.origin.as_ref().ok_or_else(|| Error::Invalid("List Execution Steps: Restore Its Frozen Origin".into()))?;
    let case = execution_state::case(origin)?;
    // One Pass Marks Each Step's First Start, Last End and Any Failure.
    let mut marks = HashMap::<&str, (Option<i64>, Option<i64>, bool)>::new();
    for entry in &marked {
        let mark = marks.entry(entry.step.as_str()).or_default();
        match entry.kind.as_str() {
            "step:start" if mark.0.is_none() => mark.0 = Some(entry.receipt_ns),
            "step:end" => mark.1 = Some(entry.receipt_ns),
            "step:failure" => mark.2 = true,
            _ => {}
        }
    }
    let mut steps = Vec::new();
    for (index, step) in case.steps.iter().enumerate() {
        let metadata =
            step.metadata.as_ref().ok_or_else(|| Error::Invalid("List Execution Steps: Restore Its Frozen Step Metadata".into()))?;
        let (started, finished, failed) = marks.get(metadata.identifier.as_str()).copied().unwrap_or_default();
        let status = match (started, finished) {
            (_, Some(_)) if failed => StepStatus::Failed,
            (_, Some(_)) => StepStatus::Passed,
            (Some(_), None) if fixed.state == ExecutionState::Sealed => StepStatus::Cancelled,
            (Some(_), None) => StepStatus::Running,
            (None, None) => StepStatus::Pending,
        };
        steps.push(ExecutionStep {
            step_id: metadata.identifier.clone(),
            metadata: step.metadata.clone(),
            ordinal: index as u64,
            status: status as i32,
            started_at: started.map(crate::host::projection::timestamp),
            finished_at: finished.map(crate::host::projection::timestamp),
            ..Default::default()
        });
    }
    let position = Position {
        history: Some(History {
            store: store.identity().into(),
            epoch: fixed.execution.identifier.clone(),
        }),
        sequence: fixed.frontier,
    };
    Ok(ExecutionsStepsResponse { steps, resolved_at: Some(position) })
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::{StepStatus, Store, response_at};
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
}

crate::native::unary!(ExecutionsStepsRequest, ExecutionsStepsResponse, context, "dokime.host.v1", "Executions", "Steps");
