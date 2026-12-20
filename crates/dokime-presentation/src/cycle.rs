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
    model::{FileValue, Parameter, Termination, Value, value::Kind},
};
use prost_types::Timestamp;
use std::collections::{BTreeSet, HashMap};

/// What a cycle, case, execution, step or criterion reached; renderers choose colour and icon
/// from it instead of from its label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Planned,
    Queued,
    Running,
    Finalizing,
    Pending,
    Passed,
    Completed,
    Failed,
    Errored,
    Blocked,
    Skipped,
    Stopped,
    Interrupted,
    Invalidated,
    NotRun,
    NotEvaluated,
    Unavailable,
}

/// How a status reads at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Active,
    Success,
    Warning,
    Failure,
}

impl Status {
    pub fn label(self) -> &'static str {
        use Status::*;
        match self {
            Planned => "Planned",
            Queued => "Queued",
            Running => "Running",
            Finalizing => "Finalizing",
            Pending => "Pending",
            Passed => "Passed",
            Completed => "Completed",
            Failed => "Failed",
            Errored => "Errored",
            Blocked => "Blocked",
            Skipped => "Skipped",
            Stopped => "Stopped",
            Interrupted => "Interrupted",
            Invalidated => "Invalidated",
            NotRun => "Not Run",
            NotEvaluated => "Not Evaluated",
            Unavailable => "Unavailable",
        }
    }

    pub fn tone(self) -> Tone {
        use Status::*;
        match self {
            Running | Finalizing | Queued => Tone::Active,
            Passed | Completed => Tone::Success,
            Failed | Errored | Blocked => Tone::Failure,
            Stopped | Interrupted | Invalidated => Tone::Warning,
            Planned | Pending | Skipped | NotRun | NotEvaluated | Unavailable => Tone::Neutral,
        }
    }

    /// Still running or about to: the execution's elapsed time keeps counting.
    pub fn active(self) -> bool {
        matches!(self, Status::Running | Status::Finalizing | Status::Queued)
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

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
        "Waiting"
    } else if c.status() == CycleStatus::Running {
        "Running"
    } else {
        "Open"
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
pub fn case_status(s: CaseStatus) -> Status {
    use CaseStatus::*;
    match s {
        Planned => Status::Planned,
        Queued => Status::Queued,
        Running => Status::Running,
        Passed => Status::Passed,
        Failed => Status::Failed,
        Blocked => Status::Blocked,
        Skipped => Status::Skipped,
        Invalidated => Status::Invalidated,
        Cancelled | Stopped => Status::Stopped,
        Interrupted => Status::Interrupted,
        _ => Status::NotRun,
    }
}
pub fn result_status(s: ResultStatus) -> Status {
    match s {
        ResultStatus::Passed => Status::Passed,
        ResultStatus::Failed => Status::Failed,
        ResultStatus::Blocked => Status::Blocked,
        ResultStatus::Cancelled => Status::Stopped,
        _ => Status::Pending,
    }
}
pub fn outcome(o: &ExecutionOutcome) -> Option<(Status, &str)> {
    Some(match o.attribution.as_ref()? {
        Attribution::Evaluated(e) => (result_status(e.status()), &e.reason),
        Attribution::Declared(e) => (result_status(e.status()), &e.reason),
        Attribution::NotEvaluated(e) => (
            match e.termination() {
                Termination::Completed => Status::Completed,
                Termination::Failed => Status::Failed,
                Termination::Cancelled | Termination::Stopped => Status::Stopped,
                Termination::Interrupted => Status::Interrupted,
                Termination::NotRun => Status::NotRun,
                _ => Status::Skipped,
            },
            &e.reason,
        ),
    })
}
pub fn execution_status(e: &ExecutionDetail) -> Status {
    if e.summary.as_ref().is_some_and(|s| s.state() == ExecutionState::Open) {
        let controls = e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref());
        return if e.live_state() == LiveExecutionState::CleaningUp {
            Status::Finalizing
        } else if controls.is_some_and(|c| c.request_id.is_some()) || e.live_state.is_some() && e.live_state() != LiveExecutionState::Queued
        {
            Status::Running
        } else {
            Status::Planned
        };
    }
    match e.outcome.as_ref().or_else(|| e.summary.as_ref()?.outcome.as_ref()).and_then(outcome) {
        Some((Status::Blocked, _)) => Status::Failed,
        Some((status, _)) => status,
        None => Status::Unavailable,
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
    let active = execution_status(e).active();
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
    pub status: Status,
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
                        StepStatus::Running => Status::Running,
                        StepStatus::Passed => Status::Passed,
                        StepStatus::Failed => Status::Failed,
                        StepStatus::Skipped => Status::Skipped,
                        StepStatus::Cancelled => Status::Stopped,
                        _ => Status::Pending,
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
                        CriterionStatus::Passed => Status::Passed,
                        CriterionStatus::Failed => Status::Failed,
                        CriterionStatus::Errored => Status::Errored,
                        CriterionStatus::NotEvaluated => Status::NotEvaluated,
                        _ => Status::Pending,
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
/// One parameter as a table row: its name, its unit symbol (shown muted beside the name) and its value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParameterRow {
    pub label: String,
    pub unit: String,
    pub value: String,
    /// Everything the parameter declares, as label and value pairs, for its detail dialog.
    pub details: Vec<(String, String)>,
    /// The file behind a file input.
    pub file: Option<FileValue>,
}

pub fn parameter_rows(values: &HashMap<String, Value>, defs: &[Parameter]) -> Vec<ParameterRow> {
    let mut remaining: BTreeSet<_> = values.keys().collect();
    let mut rows = vec![];
    for p in defs {
        if let Some(m) = &p.metadata
            && remaining.remove(&m.identifier)
        {
            rows.push(parameter_row(&m.identifier, &m.label, &p.unit, &values[&m.identifier], Some(p)))
        }
    }
    for key in remaining {
        rows.push(parameter_row(key, "", "", &values[key], None))
    }
    rows
}
/// The details a parameter declares, only those it has: identifier, description, type, unit,
/// limits, choices, group, tags and attributes.
fn details(key: &str, unit: &str, def: Option<&Parameter>) -> Vec<(String, String)> {
    let mut out = vec![("Identifier".to_owned(), key.to_owned())];
    let Some(def) = def else {
        if !unit.is_empty() {
            out.push(("Unit".into(), unit.into()));
        }
        return out;
    };
    let meta = def.metadata.clone().unwrap_or_default();
    let mut push = |label: &str, value: String| {
        if !value.is_empty() {
            out.push((label.to_owned(), value));
        }
    };
    push("Description", meta.description.clone());
    let kind = dokime_protocol::model::ValueType::try_from(def.r#type).ok().filter(|t| *t as i32 != 0);
    push("Type", kind.map(|t| format::title(&t.as_str_name().to_lowercase().replace("value_type_", ""))).unwrap_or_default());
    push("Unit", unit.to_owned());
    push("Required", if def.required { "Yes".into() } else { String::new() });
    push("Minimum", def.min.map(|v| format::number(v, None, None)).unwrap_or_default());
    push("Maximum", def.max.map(|v| format::number(v, None, None)).unwrap_or_default());
    push(
        "Allowed Values",
        if def.choices.is_empty() {
            String::new()
        } else {
            def.choices.iter().map(|c| format::value(c, None)).collect::<Vec<_>>().join(", ")
        },
    );
    push("Group", def.group.clone());
    push("Tags", meta.tags.join(", "));
    let mut attributes: Vec<_> = meta.attributes.iter().map(|(k, v)| (format::title(k), format::value(v, None))).collect();
    attributes.sort();
    out.extend(attributes.into_iter().filter(|(_, v)| !v.is_empty()));
    out
}

/// One parameter row: `label` and `u` as declared (either may be empty), its value and, with
/// `def`, the declaration behind its details.
pub fn parameter_row(key: &str, label: &str, u: &str, v: &Value, def: Option<&Parameter>) -> ParameterRow {
    let mut row = parameter(key, label, u, v);
    row.details = details(key, &row.unit, def);
    if let Some(Kind::File(file)) = &v.kind {
        let digest = file.sha256.iter().map(|b| format!("{b:02x}")).collect();
        let size = crate::artifacts::size(file.size_bytes);
        row.details.extend([("Source".into(), format::source(file).into()), ("Size".into(), size), ("SHA-256".into(), digest)]);
        row.file = Some(file.clone());
    }
    row
}

fn parameter(key: &str, label: &str, u: &str, v: &Value) -> ParameterRow {
    // A name such as `duration_s` carries its unit: "Duration" with a muted "s", never "Duration S".
    let (fallback, inferred) = format::field(key, u);
    // A label that is only the identifier title-cased ("Duration S") is no label of its own.
    let label = if label.trim().is_empty() || label == format::title(key) { &fallback } else { label };
    let u = if u.trim().is_empty() { inferred.as_str() } else { u };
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
        return if let Some(f) = figures {
            ParameterRow {
                label: label.into(),
                unit: format::symbol(unit),
                value: f.join(", "),
                ..Default::default()
            }
        } else {
            ParameterRow {
                label: label.into(),
                unit: String::new(),
                value: parts.join(", "),
                ..Default::default()
            }
        };
    }
    ParameterRow {
        label: label.into(),
        unit: format::symbol(u),
        value: match v.kind {
            Some(Kind::Boolean(b)) => if b { "True" } else { "False" }.into(),
            _ => format::value(v, None),
        },
        ..Default::default()
    }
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

    #[test]
    fn unit_suffix_leaves_the_label() {
        let value = Value {
            kind: Some(Kind::Number(2.5)),
            ..Default::default()
        };
        for label in ["", "Rotate S"] {
            let row = parameter_row("rotate_s", label, "", &value, None);
            assert_eq!((row.label.as_str(), row.unit.as_str()), ("Rotate", "s"));
        }
    }
}
