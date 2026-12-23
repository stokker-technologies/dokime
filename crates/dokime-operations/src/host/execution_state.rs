/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution State

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

// Third Party Imports
use harmos_protocol::model::{Declarations, ReadCut, ResourceRevision};
use prost::Message;
use prost_types::Timestamp;

// Local Imports
use crate::host::{Context, cases, projection};
use crate::{Error, Result};
use dokime_protocol::host::ArchiveScope;
use dokime_protocol::host::CaseActions;
use dokime_protocol::host::CaseParameter;
use dokime_protocol::host::CaseStatus;
use dokime_protocol::host::CaseSummary;
use dokime_protocol::host::CycleStatus;
use dokime_protocol::host::CycleSummary;
use dokime_protocol::host::ExecutionDetail;
use dokime_protocol::host::ExecutionSummary;
use dokime_protocol::host::PlannedCase;
use dokime_protocol::host::ReportState;
use dokime_protocol::host::ReportStatus;
use dokime_protocol::host::ResultStatus;
use dokime_protocol::host::ResultSummary;
use dokime_protocol::host::execution_outcome::Attribution;
use dokime_protocol::model::ExecutionProgressValue;
use dokime_protocol::model::Metadata;
use dokime_protocol::model::Origin;
use dokime_protocol::model::Suites;
use dokime_protocol::model::Termination;
use dokime_protocol::model::TestCase;
use dokime_protocol::model::Value;
use dokime_protocol::model::origin::Kind;
use dokime_storage::{CycleRow, ExecutionCut, ExecutionSnapshot, ExecutionState};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) fn read(context: &Context, id: &str) -> Result<ExecutionSnapshot> {
    let cut = existing_cut(context, id)?;
    Ok(ExecutionSnapshot {
        execution: cut.execution,
        state: cut.state,
        seal: cut.seal,
        evidence: Vec::new(),
        samples: Vec::new(),
    })
}
/// The Execution's Cut Holding Only Its Evidence of `kinds`, Read Through the Kind Index.
pub(crate) fn evidence_of(context: &Context, id: &str, kinds: &[&str]) -> Result<ExecutionSnapshot> {
    let cut = existing_cut(context, id)?;
    Ok(ExecutionSnapshot {
        evidence: context.host.store().evidence_of_kinds(id, kinds, cut.frontier)?,
        execution: cut.execution,
        state: cut.state,
        seal: cut.seal,
        samples: Vec::new(),
    })
}
pub(crate) fn observed(context: &Context) -> ReadCut {
    ReadCut {
        positions: Vec::new(),
        revisions: vec![ResourceRevision {
            name: format!("runtime/{}/{}", context.host.identity().backend_id, context.host.identity().epoch),
            revision: context.host.changes().borrow().to_be_bytes().to_vec(),
        }],
    }
}
pub(crate) fn case(origin: &Origin) -> Result<&TestCase> {
    match origin.kind.as_ref() {
        Some(Kind::PluginRun(run)) => {
            run.test_case.as_ref().ok_or_else(|| Error::Invalid("Inspect Case: Supply Its Frozen TestCase".into()))
        }
        _ => Err(Error::Invalid("Inspect Case: Select a PluginRun Origin".into())),
    }
}
/// The Cycle's Executions in Admission Order, Read Through the Cycle's Own Index.
pub(crate) fn snapshots(context: &Context, cycle: &str) -> Result<Vec<ExecutionSnapshot>> {
    Ok(context.host.store().cycle_rows(cycle)?.into_iter().map(|row| row.snapshot).collect())
}
pub(crate) fn summary(context: &Context, snapshot: &ExecutionSnapshot) -> Result<ExecutionSummary> {
    let (case_id, _, archived) = context.host.store().execution_presentation(&snapshot.execution.identifier)?;
    let mut summary = projection::summary(snapshot, context.host.controls(&snapshot.execution.identifier)?);
    summary.case_id = case_id;
    summary.archived = archived;
    Ok(summary)
}
pub(crate) async fn cycle(context: &Context, id: &str) -> Result<CycleSummary> {
    let rows = context.host.store().cycle_rows(id)?;
    let saved = saved(context, id, &rows).await?;
    let case_count = cases::storage::list(context, id, &bound(&rows)).await?.len() as u64;
    summarize(context, saved, &rows, case_count)
}
/// Every Cycle, Read With One Pass Over the Stored Cases and One Indexed Read per Cycle.
pub(crate) async fn cycles(context: &Context) -> Result<Vec<CycleSummary>> {
    let mut saved: BTreeMap<_, _> =
        crate::host::cycles::stored::list(context).await?.into_iter().map(|cycle| (cycle.cycle_id.clone(), cycle)).collect();
    let mut ids: BTreeSet<_> = saved.keys().cloned().collect();
    ids.extend(context.host.store().execution_cycles()?);
    let keys = cases::storage::keys(context).await?;
    let root = keys.get("");
    let mut cycles = Vec::with_capacity(ids.len());
    for id in ids {
        let rows = context.host.store().cycle_rows(&id)?;
        let registered = keys.get(&id).map_or(0, HashSet::len);
        let adopted = bound(&rows).iter().filter(|case| root.is_some_and(|root| root.contains(*case))).count();
        let cycle = saved.remove(&id).unwrap_or_else(|| CycleSummary {
            cycle_id: id.clone(),
            ..Default::default()
        });
        cycles.push(summarize(context, cycle, &rows, (registered + adopted) as u64)?);
    }
    Ok(cycles)
}
/// Whether the Cycle Is Sealed, Read From Its Saved Record.
pub(crate) async fn sealed(context: &Context, id: &str) -> Result<bool> {
    match crate::host::cycles::stored::get(context, id).await? {
        Some(cycle) => Ok(cycle.sealed),
        None if context.host.store().cycle_executions(id)?.is_empty() => {
            Err(Error::NotFound("Inspect Cycle: Select an Existing Cycle".into()))
        }
        None => Ok(false),
    }
}
/// How Many Cases the Cycle Holds.
pub(crate) async fn case_count(context: &Context, id: &str) -> Result<u64> {
    let rows = context.host.store().cycle_rows(id)?;
    Ok(cases::storage::list(context, id, &bound(&rows)).await?.len() as u64)
}
pub(crate) async fn cases(context: &Context, cycle_id: &str) -> Result<Vec<CaseSummary>> {
    let rows = context.host.store().cycle_rows(cycle_id)?;
    saved(context, cycle_id, &rows).await?;
    let mut attempts = HashMap::<_, Vec<_>>::new();
    for row in &rows {
        attempts.entry(row.case_id.as_str()).or_default().push(row);
    }
    cases::storage::list(context, cycle_id, &bound(&rows))
        .await?
        .into_iter()
        .map(|case| {
            let rows = attempts.get(case.case_id.as_str()).map(Vec::as_slice).unwrap_or_default();
            case_summary(context, case, rows)
        })
        .collect()
}
/// A Case of the Cycle With Its Summary, Read Without Rebuilding the Whole Cycle.
pub(crate) async fn planned(context: &Context, cycle: &str, case: &str) -> Result<(PlannedCase, CaseSummary)> {
    let missing = || Error::NotFound("Inspect Case: Select a Case in This Cycle".into());
    let (owner, planned) = cases::storage::find(context, case).await?.ok_or_else(missing)?;
    let rows = context.host.store().cycle_rows(cycle)?;
    let attempts: Vec<_> = rows.iter().filter(|row| row.case_id == case).collect();
    if owner != cycle && !(owner.is_empty() && !attempts.is_empty()) {
        return Err(missing());
    }
    let summary = case_summary(context, planned.clone(), &attempts)?;
    Ok((planned, summary))
}

pub(crate) fn parameters(parameters: &HashMap<String, Value>) -> Vec<CaseParameter> {
    let mut rows: Vec<_> = parameters
        .iter()
        .map(|(name, value)| CaseParameter {
            name: name.clone(),
            value: Some(value.clone()),
        })
        .collect();
    rows.sort_by(|left, right| left.name.cmp(&right.name));
    rows
}
pub(crate) fn archive_matches(scope: Option<i32>, archived: bool) -> Result<bool> {
    Ok(
        match scope
            .map(ArchiveScope::try_from)
            .transpose()
            .map_err(|_| Error::Invalid("List: Choose a Valid Archive Scope".into()))?
            .unwrap_or(ArchiveScope::Unarchived)
        {
            ArchiveScope::Unarchived | ArchiveScope::Unspecified => !archived,
            ArchiveScope::Archived => archived,
            ArchiveScope::All => true,
        },
    )
}
pub(crate) fn time(value: Option<Timestamp>) -> (i64, i32) {
    value.map(|value| (value.seconds, value.nanos)).unwrap_or_default()
}

pub(crate) async fn detail(context: &Context, name: &str) -> Result<ExecutionDetail> {
    let snapshot = read(context, name)?;
    let progress = context.host.store().resource_value(name, "progress", None)?;
    let controls = context.host.controls(name)?;
    let summary = summary(context, &snapshot)?;
    let outcomes = context.host.store().cycle_outcomes(&snapshot.execution.cycle)?;
    let cycle_counts = projection::counts(&outcomes);
    let frozen = crate::host::reports::create::frozen(context, name).await?.is_some();
    let schemas = dokime_storage::frozen_schemas(&snapshot.execution.catalog)?;
    let (started_at, finished_at) = context.host.store().execution_times(name)?;
    let (admitted_suite, admitted_template) =
        template_metadata(&snapshot)?.map(|(suite, template)| (suite, Some(template))).unwrap_or_default();
    Ok(ExecutionDetail {
        admitted_suite,
        admitted_template,
        progress: Some(ExecutionProgressValue::decode(progress.payload.as_slice())?),
        resolved_at: Some(progress.resolved_at),
        started_at: started_at.map(projection::timestamp),
        finished_at: if snapshot.state == ExecutionState::Sealed { finished_at.map(projection::timestamp) } else { None },
        input_parameter_count: snapshot
            .execution
            .origin
            .as_ref()
            .and_then(|origin| case(origin).ok())
            .map_or(0, |case| case.parameters.len() as u64),
        step_count: snapshot.execution.origin.as_ref().and_then(|origin| case(origin).ok()).map_or(0, |case| case.steps.len() as u64),
        summary: Some(summary),
        controls: Some(controls),
        cycle_counts: Some(cycle_counts),
        report: Some(ReportStatus {
            state: if frozen { ReportState::Ready } else { ReportState::Pending } as i32,
            ..Default::default()
        }),
        cycle_id: snapshot.execution.cycle.clone(),
        scope: Some(projection::scope(&snapshot)),
        origin: snapshot.execution.origin.clone(),
        outcome: snapshot.execution.outcome.clone(),
        seal: snapshot.seal.clone(),
        provenance: snapshot.execution.provenance.clone(),
        schemas: Some(schemas),
        ..Default::default()
    })
}

/* === Private Functions === */

pub(crate) fn template_metadata(snapshot: &ExecutionSnapshot) -> Result<Option<(Option<Metadata>, Metadata)>> {
    let Some(Kind::PluginRun(run)) = snapshot.execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()) else {
        return Ok(None);
    };
    let catalog = Declarations::decode(snapshot.execution.catalog.as_slice())?;
    for section in catalog.sections {
        if section.r#type != "dokime.model.v1.Suites" {
            continue;
        }
        for suite in Suites::decode(section.payload.as_slice())?.suites {
            let metadata =
                suite.templates.into_iter().filter_map(|template| template.metadata).find(|metadata| metadata.identifier == run.template);
            if let Some(metadata) = metadata {
                return Ok(Some((suite.metadata, metadata)));
            }
        }
    }
    Ok(None)
}

/// The Saved Cycle, or a Bare One for a Cycle Known Only by Its Executions.
async fn saved(context: &Context, id: &str, rows: &[CycleRow]) -> Result<CycleSummary> {
    crate::host::cycles::stored::get(context, id)
        .await?
        .or_else(|| {
            (!rows.is_empty()).then(|| CycleSummary {
                cycle_id: id.into(),
                ..Default::default()
            })
        })
        .ok_or_else(|| Error::NotFound("Inspect Cycle: Select an Existing Cycle".into()))
}

/// The Case IDs the Cycle's Executions Bind.
fn bound(rows: &[CycleRow]) -> HashSet<String> {
    rows.iter().map(|row| row.case_id.clone()).collect()
}

fn summarize(context: &Context, mut cycle: CycleSummary, rows: &[CycleRow], case_count: u64) -> Result<CycleSummary> {
    if cycle.metadata.as_ref().is_none_or(|metadata| metadata.label.is_empty()) {
        for row in rows {
            if let Some((Some(metadata), _)) = template_metadata(&row.snapshot)?
                && !metadata.label.is_empty()
            {
                cycle.metadata = Some(metadata);
                break;
            }
        }
    }
    let mut running = 0;
    let mut queued = 0;
    let mut paused = cycle.status == CycleStatus::Paused as i32;
    for row in rows {
        let controls = context.host.controls(&row.snapshot.execution.identifier)?;
        running += u64::from(controls.running);
        queued += u64::from(controls.can_start);
        paused |= controls.paused;
    }
    let counts = projection::counts(rows.iter().filter_map(|row| row.snapshot.execution.outcome.as_ref()));
    let mut result = ResultSummary {
        status: counts.result_status.unwrap_or(ResultStatus::Pending as i32),
        declared: counts.declared_count as u32,
        not_evaluated: counts.not_evaluated_count as u32,
        ..Default::default()
    };
    for row in rows {
        if let Some(Attribution::Evaluated(outcome)) =
            row.snapshot.execution.outcome.as_ref().and_then(|outcome| outcome.attribution.as_ref())
        {
            match ResultStatus::try_from(outcome.status).unwrap_or_default() {
                ResultStatus::Passed => result.passed += 1,
                ResultStatus::Failed => result.failed += 1,
                ResultStatus::Blocked => result.blocked += 1,
                _ => {}
            }
        }
    }
    cycle.case_count = case_count;
    cycle.execution_count = rows.len() as u64;
    cycle.running_count = running;
    cycle.queued_count = queued;
    cycle.status = if paused {
        CycleStatus::Paused
    } else if running > 0 {
        CycleStatus::Running
    } else if queued > 0 || rows.is_empty() {
        CycleStatus::Ready
    } else if result.failed > 0 {
        CycleStatus::Failed
    } else {
        CycleStatus::Completed
    } as i32;
    cycle.result = Some(result);
    cycle.observed_cursor = Some(observed(context));
    Ok(cycle)
}

/// A Planned Case's Summary From Its Executions (`rows`, in Admission Order).
fn case_summary(context: &Context, case: PlannedCase, rows: &[&CycleRow]) -> Result<CaseSummary> {
    let mut entry = CaseSummary {
        case_id: case.case_id,
        template_id: case.template_id,
        suite_id: case.suite_id,
        metadata: case.metadata,
        ordinal: case.ordinal,
        status: CaseStatus::Planned as i32,
        actions: Some(CaseActions {
            delete: true,
            unavailable_reasons: Vec::new(),
        }),
        ..Default::default()
    };
    for row in rows {
        let snapshot = &row.snapshot;
        if !matches!(snapshot.execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()), Some(Kind::PluginRun(_))) {
            continue;
        }
        let controls = context.host.controls(&snapshot.execution.identifier)?;
        entry.attempt_count += 1;
        entry.latest_execution_id = Some(snapshot.execution.identifier.clone());
        entry.latest_execution_status = Some(projection::summary(snapshot, controls.clone()).state);
        entry.latest_execution_outcome = snapshot.execution.outcome.clone();
        entry.status = if controls.running {
            CaseStatus::Running
        } else if snapshot.state != ExecutionState::Sealed {
            CaseStatus::Queued
        } else {
            match snapshot.execution.outcome.as_ref().and_then(|outcome| outcome.attribution.as_ref()) {
                Some(Attribution::Evaluated(outcome)) if outcome.status() == ResultStatus::Passed => CaseStatus::Passed,
                Some(Attribution::Declared(outcome)) if outcome.status() == ResultStatus::Passed => CaseStatus::Passed,
                Some(Attribution::Evaluated(_) | Attribution::Declared(_)) => CaseStatus::Failed,
                Some(Attribution::NotEvaluated(outcome)) => match outcome.termination() {
                    Termination::Completed => CaseStatus::Completed,
                    Termination::Failed => CaseStatus::Failed,
                    Termination::NotRun => CaseStatus::NotRun,
                    Termination::Stopped => CaseStatus::Stopped,
                    _ => CaseStatus::Interrupted,
                },
                None => CaseStatus::Interrupted,
            }
        } as i32;
        entry.actions = Some(CaseActions {
            delete: false,
            unavailable_reasons: vec!["The Case Has Execution Evidence".into()],
        });
    }
    Ok(entry)
}

fn existing_cut(context: &Context, id: &str) -> Result<ExecutionCut> {
    context.host.store().cut(id).map_err(|source| match source {
        dokime_storage::Error::NotFound(message) => Error::NotFound(message),
        source => Error::Storage(source),
    })
}

/* === Tests === */
