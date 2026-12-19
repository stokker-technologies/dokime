// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Ordered case attempts, execution progress and report sections.

use crate::format;
use dokime_protocol::{
    host::{execution_outcome::Attribution, *},
    model::{Parameter, Termination, Value, value::Kind},
};
use prost_types::Timestamp;
use std::collections::{BTreeSet, HashMap};

pub struct Row<'a> {
    pub case: &'a CaseSummary,
    pub execution: Option<&'a ExecutionSummary>,
    pub newest: bool,
    pub ordinal: usize,
}

pub fn rows<'a>(cases: &'a [CaseSummary], executions: &'a [ExecutionSummary]) -> Vec<Row<'a>> {
    let owners: HashMap<_, _> = cases.iter().map(|c| (&c.case_id, c)).collect();
    let mut ordered: Vec<_> = executions.iter().filter_map(|e| Some((*owners.get(&e.case_id)?, e))).collect();
    ordered.sort_by_key(|(_, e)| e.ordinal);
    let mut latest = HashMap::new();
    let mut rows: Vec<Row> = vec![];
    for (case, e) in ordered {
        if let Some(i) = latest.insert(&case.case_id, rows.len()) {
            rows[i].newest = false
        }
        rows.push(Row {
            case,
            execution: Some(e),
            newest: true,
            ordinal: rows.len() + 1,
        })
    }
    for case in cases.iter().filter(|c| !latest.contains_key(&c.case_id)) {
        rows.push(Row {
            case,
            execution: None,
            newest: true,
            ordinal: rows.len() + 1,
        })
    }
    rows
}
pub fn cases(count: u64) -> String {
    format!("{count} Case{}", if count == 1 { "" } else { "s" })
}
pub fn cycle_label(c: &CycleSummary, waiting: bool) -> &'static str {
    if c.sealed {
        "Sealed"
    } else if waiting {
        "Active · Waiting"
    } else if c.status() == CycleStatus::Running {
        "Active · Running"
    } else {
        "Active · Idle"
    }
}
pub fn sealed_case(status: CaseStatus) -> bool {
    matches!(
        status,
        CaseStatus::Passed
            | CaseStatus::Failed
            | CaseStatus::Blocked
            | CaseStatus::Stopped
            | CaseStatus::Cancelled
            | CaseStatus::Interrupted
            | CaseStatus::Skipped
            | CaseStatus::NotRun
    )
}
pub fn case_label(s: CaseStatus) -> &'static str {
    use CaseStatus::*;
    match s {
        Planned => "Planned",
        Queued => "Queued",
        Running => "Running",
        Passed => "Passed",
        Failed => "Failed",
        Blocked => "Blocked",
        Skipped => "Skipped",
        Invalidated => "Invalidated",
        Cancelled | Stopped => "Stopped",
        Interrupted => "Interrupted",
        _ => "Not Run",
    }
}
pub fn result_label(s: ResultStatus) -> &'static str {
    match s {
        ResultStatus::Passed => "Passed",
        ResultStatus::Failed => "Failed",
        ResultStatus::Blocked => "Blocked",
        ResultStatus::Cancelled => "Stopped",
        _ => "Pending",
    }
}
pub fn outcome(o: &ExecutionOutcome) -> Option<(&'static str, &str)> {
    Some(match o.attribution.as_ref()? {
        Attribution::Evaluated(e) => (result_label(e.status()), &e.reason),
        Attribution::Declared(e) => (result_label(e.status()), &e.reason),
        Attribution::NotEvaluated(e) => (
            match e.termination() {
                Termination::Completed => "Completed",
                Termination::Failed => "Failed",
                Termination::Cancelled | Termination::Stopped => "Stopped",
                Termination::Interrupted => "Interrupted",
                Termination::NotRun => "Not Run",
                _ => "Skipped",
            },
            &e.reason,
        ),
    })
}
pub fn execution_label(e: &ExecutionDetail) -> &'static str {
    if e.summary.as_ref().is_some_and(|s| s.state() == ExecutionState::Open) {
        let controls = e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref());
        return if e.live_state() == LiveExecutionState::CleaningUp {
            "Finalizing"
        } else if controls.is_some_and(|c| c.request_id.is_some()) || e.live_state.is_some() && e.live_state() != LiveExecutionState::Queued
        {
            "Running"
        } else {
            "Planned"
        };
    }
    match e.outcome.as_ref().or_else(|| e.summary.as_ref()?.outcome.as_ref()).and_then(outcome) {
        Some(("Blocked", _)) => "Failed",
        Some((label, _)) => label,
        None => "Unavailable",
    }
}
fn elapsed(start: Option<&Timestamp>, end: Option<&Timestamp>, now: Option<&Timestamp>) -> Option<String> {
    let s = (format::seconds(end.or(now)?) - format::seconds(start?)).max(0.);
    format::duration(if end.is_some() { s } else { s.floor() })
}
pub fn progress(e: &ExecutionDetail, steps: &[ExecutionStep], now: Option<&Timestamp>) -> String {
    let mut parts = vec![];
    if !steps.is_empty() {
        let done =
            steps.iter().filter(|s| !matches!(s.status(), StepStatus::Running | StepStatus::Pending | StepStatus::Unspecified)).count();
        parts.push(format!("{done} of {} steps finished", steps.len()))
    }
    let active = matches!(execution_label(e), "Running" | "Waiting" | "Finalizing" | "Queued");
    if let Some(t) = elapsed(e.started_at.as_ref(), e.finished_at.as_ref(), now.filter(|_| active)) {
        parts.push(t)
    }
    parts.join(" · ")
}
pub enum Record<'a> {
    Step(&'a ExecutionStep),
    Criterion(&'a ExecutionCriterion),
}
pub struct StepRow<'a> {
    pub record: Record<'a>,
    pub label: &'a str,
    pub status: &'static str,
    pub duration: Option<String>,
    pub message: &'a str,
}
pub fn step_rows<'a>(page: &'a ExecutionsStepsResponse, now: Option<&Timestamp>) -> Vec<StepRow<'a>> {
    let mut records: Vec<_> = page.steps.iter().map(Record::Step).chain(page.criteria.iter().map(Record::Criterion)).collect();
    records.sort_by_key(|r| match r {
        Record::Step(s) => (s.ordinal, 0, s.step_id.as_str()),
        Record::Criterion(c) => (c.ordinal, 1, ""),
    });
    records
        .into_iter()
        .map(|record| {
            let (meta, status, duration, message) = match record {
                Record::Step(s) => {
                    let status = match s.status() {
                        StepStatus::Running => "Running",
                        StepStatus::Passed => "Passed",
                        StepStatus::Failed => "Failed",
                        StepStatus::Skipped => "Skipped",
                        StepStatus::Cancelled => "Stopped",
                        _ => "Pending",
                    };
                    let time = match s.status() {
                        StepStatus::Pending | StepStatus::Unspecified => None,
                        StepStatus::Running => elapsed(s.started_at.as_ref(), None, now),
                        _ => elapsed(s.started_at.as_ref(), s.finished_at.as_ref(), None),
                    };
                    (&s.metadata, status, time, s.detail.as_ref().map_or("", |d| d.message.as_str()))
                }
                Record::Criterion(c) => (
                    &c.metadata,
                    match c.status() {
                        CriterionStatus::Passed => "Passed",
                        CriterionStatus::Failed => "Failed",
                        CriterionStatus::Errored => "Errored",
                        CriterionStatus::NotEvaluated => "Not Evaluated",
                        _ => "Pending",
                    },
                    None,
                    c.message.as_deref().unwrap_or_default(),
                ),
            };
            StepRow {
                record,
                label: meta.as_ref().map_or("", |m| m.label.as_str()),
                status,
                duration,
                message,
            }
        })
        .collect()
}
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    StepsAndCriteria,
    Notes,
    Media,
    Files,
    Report,
    Records,
    Traceability,
}
pub fn sections(cards: impl IntoIterator<Item = DocumentCardKind>) -> BTreeSet<Section> {
    use DocumentCardKind::*;
    cards
        .into_iter()
        .map(|k| match k {
            Steps | Criteria => Section::StepsAndCriteria,
            Notes => Section::Notes,
            Media => Section::Media,
            Artifacts => Section::Files,
            Records => Section::Records,
            Traceability => Section::Traceability,
            _ => Section::Report,
        })
        .collect()
}
pub fn parameter_rows(values: &HashMap<String, Value>, defs: &[Parameter]) -> Vec<(String, String)> {
    let mut remaining: BTreeSet<_> = values.keys().collect();
    let mut rows = vec![];
    for p in defs {
        if let Some(m) = &p.metadata
            && remaining.remove(&m.identifier)
        {
            rows.push(parameter(&m.identifier, &m.label, &p.unit, &values[&m.identifier]))
        }
    }
    for key in remaining {
        rows.push(parameter(key, &format::title(key), "", &values[key]))
    }
    rows
}
fn parameter(key: &str, label: &str, u: &str, v: &Value) -> (String, String) {
    let fallback = format::title(key);
    let label = if label.trim().is_empty() { &fallback } else { label };
    let scale = match u.trim() {
        "µs" | "us" => Some(1e-6),
        "ms" => Some(0.001),
        "s" => Some(1.),
        "min" => Some(60.),
        "h" => Some(3600.),
        "" if key.ends_with("_ms") => Some(0.001),
        "" if key.ends_with("_s") || key.contains("duration") => Some(1.),
        _ => None,
    };
    let values = match &v.kind {
        Some(Kind::List(l)) => l.values.as_slice(),
        _ => std::slice::from_ref(v),
    };
    if let Some(parts) = values
        .iter()
        .map(|v| match v.kind {
            Some(Kind::Exact(_) | Kind::UnsignedInteger(_)) => None,
            _ => format::duration(format::numeric(v)? * scale?),
        })
        .collect::<Option<Vec<_>>>()
        && let Some((_, unit)) = parts.first().and_then(|s| s.rsplit_once(' '))
    {
        let figures = parts.iter().map(|s| s.rsplit_once(' ').filter(|(_, u)| *u == unit).map(|(v, _)| v)).collect::<Option<Vec<_>>>();
        return if let Some(f) = figures { (format::unit(label, unit), f.join(", ")) } else { (label.into(), parts.join(", ")) };
    }
    (
        format::unit(label, u),
        match v.kind {
            Some(Kind::Boolean(b)) => if b { "True" } else { "False" }.into(),
            _ => format::value(v, None),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attempts_before_unstarted_cases() {
        let cases = ["a", "b"].map(|id| CaseSummary { case_id: id.into(), ..Default::default() });
        let executions = [2, 1].map(|ordinal| ExecutionSummary {
            ordinal,
            case_id: "b".into(),
            ..Default::default()
        });
        let rows = rows(&cases, &executions);
        assert_eq!(rows[0].execution.unwrap().ordinal, 1);
        assert!(!rows[0].newest && rows[1].newest && rows[2].execution.is_none());
    }
}
