// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Frozen subjects and evidence shared by saved report readers.

use crate::{artifacts, cycle, document, format, quantity::Quantity, records, traceability};
use dokime_protocol::{
    host::{evidence::CapturedRecord, *},
    model::{ArtifactMetadata, EvidenceScope, Metadata},
};
use prost::Message;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::OnceLock};

pub use markdown::to_html as markdown;

type FrozenRecords<'a> = (&'a ReportExecution, OnceLock<Result<records::Schemas, String>>);

pub struct Report<'a> {
    pub capture: &'a ReportCapture,
    pub brand: &'a str,
    pub appearance: Option<&'a AppearanceSnapshot>,
    pub metadata: &'a ReportMetadata,
    pub cycle: &'a CycleSummary,
    pub subjects: Vec<Subject<'a>>,
    pub selected: usize,
    schemas: HashMap<&'a str, FrozenRecords<'a>>,
    files: HashMap<(u64, &'a [u8]), usize>,
}

#[derive(Clone, Copy)]
pub struct Subject<'a> {
    pub label: &'a str,
    pub status: &'static str,
    pub case: Option<&'a ReportCase>,
    pub execution: Option<&'a ReportExecution>,
    pub document: Option<&'a DocumentsGetResponse>,
}

pub fn label(meta: &Option<Metadata>) -> &str {
    meta.as_ref().map_or("", |m| m.label.as_str())
}

pub fn note_heading(n: &evidence::OperatorNote) -> String {
    [date(n.created_at), n.author.clone().unwrap_or_default()].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · ")
}

pub fn date(t: Option<prost_types::Timestamp>) -> String {
    t.map_or_else(String::new, |t| format::timestamp(&t, None, None, None, time::UtcOffset::UTC))
}

fn verify(file: &ReportFile) -> Result<(u64, &[u8]), &'static str> {
    let reference = file.file.as_ref().ok_or("Missing File Reference")?;
    let mut hash = Sha256::new();
    let mut length = 0;
    for read in &file.reads {
        hash.update(&read.data);
        length += read.data.len() as u64;
    }
    if length != reference.length || hash.finalize()[..] != reference.sha256 {
        return Err("Embedded File Digest Mismatch");
    }
    Ok((length, &reference.sha256))
}

fn detail(e: &ReportExecution) -> Option<&ExecutionDetail> {
    e.detail.as_ref()?.execution.as_ref()
}

fn verify_schemas(e: &ReportExecution) -> Result<(), &'static str> {
    let frozen = detail(e).and_then(|d| d.schemas.as_ref()).ok_or("Missing Frozen Schemas")?;
    // Concatenated repeated protobuf fields encode the merged descriptor set.
    let mut hash = Sha256::new();
    for page in &e.schemas {
        hash.update(page.types.as_ref().ok_or("Missing Schema Page")?.encode_to_vec());
    }
    if hash.finalize()[..] != frozen.digest {
        return Err("Frozen Schema Digest Mismatch");
    }
    Ok(())
}

impl<'a> Report<'a> {
    pub fn open(capture: &'a ReportCapture) -> Result<Self, &'static str> {
        let metadata = capture.report.as_ref().ok_or("Missing Report Metadata")?;
        let cycle = capture.cycle.as_ref().and_then(|c| c.cycle.as_ref()).ok_or("Missing Cycle")?;
        let appearance = capture.appearance.as_ref().and_then(|a| a.appearance.as_ref());
        let brand = appearance.map(|a| a.app_name.trim()).filter(|n| !n.is_empty()).unwrap_or("Dokime");
        let mut files = HashMap::new();
        for (i, file) in capture.files.iter().enumerate() {
            files.insert(verify(file)?, i);
        }
        let mut cases = vec![];
        let mut executions = vec![];
        let mut by_case = HashMap::new();
        let mut by_execution = HashMap::new();
        for case in &capture.cases {
            let summary = case.detail.as_ref().and_then(|d| d.value.as_ref()).and_then(|d| d.summary.as_ref()).ok_or("Missing Case")?;
            by_case.insert(&summary.case_id, case);
            cases.push(summary.clone());
        }
        for e in &capture.executions {
            verify_schemas(e)?;
            let summary = detail(e).and_then(|d| d.summary.as_ref()).ok_or("Missing Execution")?;
            by_execution.insert(&summary.execution_id, e);
            executions.push(summary.clone());
        }
        let status = match cycle.result.as_ref().map(|r| r.status()) {
            Some(ResultStatus::Passed) => "Passed",
            Some(ResultStatus::Failed) => "Failed",
            _ => "Not Evaluated",
        };
        let mut subjects = vec![Subject {
            label: label(&cycle.metadata),
            status,
            case: None,
            execution: None,
            document: capture.document.as_ref(),
        }];
        let mut selected = 0;
        for row in cycle::rows(&cases, &executions) {
            let case = by_case[&row.case.case_id];
            let execution = row.execution.map(|e| by_execution[&e.execution_id]);
            if metadata.test_execution_id.as_ref().is_some_and(|id| row.execution.is_some_and(|e| &e.execution_id == id)) {
                selected = subjects.len()
            }
            let summary = case.detail.as_ref().and_then(|d| d.value.as_ref()).and_then(|d| d.summary.as_ref()).unwrap();
            subjects.push(Subject {
                label: label(&summary.metadata),
                case: Some(case),
                execution,
                status: execution.and_then(detail).map_or_else(|| cycle::case_status(summary.status()), cycle::execution_status).label(),
                document: execution.and_then(|e| e.document.as_ref()),
            });
        }
        if metadata.test_execution_id.is_some() && selected == 0 {
            return Err("Missing Report Execution");
        }
        Ok(Self {
            capture,
            metadata,
            brand,
            appearance,
            cycle,
            schemas: by_execution.into_iter().map(|(id, e)| (id.as_str(), (e, OnceLock::new()))).collect(),
            files,
            subjects,
            selected,
        })
    }

    pub fn logo(&self, dark: bool) -> Option<&str> {
        let logos = &self.appearance?.logos;
        logos
            .iter()
            .filter(|l| l.data_uri.starts_with("data:image/"))
            .min_by_key(|l| matches!(l.variant(), LogoVariant::TransparentOnDark | LogoVariant::ContainedOnDark) != dark)
            .map(|l| l.data_uri.as_str())
    }

    pub fn parameters(&self, subject: Subject) -> Vec<cycle::ParameterRow> {
        let Some(case) = subject.case else { return vec![] };
        let summary = case.detail.as_ref().and_then(|d| d.value.as_ref()).and_then(|d| d.summary.as_ref()).unwrap();
        let defs = self
            .capture
            .suites
            .iter()
            .filter_map(|s| s.value.as_ref())
            .filter(|s| s.metadata.as_ref().is_some_and(|m| m.identifier == summary.suite_id))
            .flat_map(|s| &s.templates)
            .find(|t| t.metadata.as_ref().is_some_and(|m| m.identifier == summary.template_id))
            .map_or(&[][..], |t| t.parameters.as_slice());
        let mut values: HashMap<_, _> =
            case.parameters.iter().flat_map(|p| &p.parameters).filter_map(|p| Some((p.name.clone(), p.value.clone()?))).collect();
        for p in subject.execution.into_iter().flat_map(|e| e.inputs.iter().chain(&e.outputs)).flat_map(|p| &p.parameters) {
            if let Some(v) = &p.value {
                values.insert(p.name.clone(), v.clone());
            }
        }
        cycle::parameter_rows(&values, defs)
    }

    fn matches_scope(&self, scope: Option<&EvidenceScope>, id: Option<&str>) -> bool {
        let Some(scope) = scope else { return true };
        let Some(run) = id.and_then(|id| self.schemas.get(id)).and_then(|(e, _)| detail(e)) else { return false };
        scope.execution_id.as_deref().is_none_or(|execution| Some(execution) == id)
            && scope.case_id.as_ref().is_none_or(|case| run.summary.as_ref().is_some_and(|s| &s.case_id == case))
            && scope.template_id.as_ref().is_none_or(|template| run.admitted_template.as_ref().is_some_and(|t| &t.identifier == template))
    }

    pub fn artifacts(&self, s: Subject, scope: Option<&EvidenceScope>) -> Vec<Artifact<'a>> {
        self.capture
            .artifacts
            .iter()
            .filter_map(|a| {
                let m = a.metadata.as_ref()?;
                let id = m.scope.as_ref().and_then(|s| s.execution_id.as_deref());
                if !s.includes(id) || !self.matches_scope(scope, id) {
                    return None;
                }
                let index = a.file.as_ref().and_then(|f| self.files.get(&(f.length, f.sha256.as_slice()))).copied();
                Some(Artifact {
                    metadata: m,
                    index,
                    name: artifacts::display_path(&m.filename),
                    kind: artifacts::media_kind(m),
                    mime: artifacts::preview_type(m)
                        .or_else(|| m.content_type.clone())
                        .or_else(|| Some(a.file.as_ref()?.metadata.as_ref()?.media_type.clone()))
                        .unwrap_or_default(),
                })
            })
            .collect()
    }

    pub fn records(&self, s: Subject, scope: Option<&EvidenceScope>) -> Vec<&'a CapturedRecord> {
        self.capture
            .records
            .iter()
            .flat_map(|p| &p.records)
            .filter(|r| {
                let id = r.scope.as_ref().and_then(|s| s.execution_id.as_deref());
                s.includes(id) && self.matches_scope(scope, id)
            })
            .collect()
    }

    pub fn trace(&self, s: Subject, scope: Option<&EvidenceScope>) -> Vec<TraceGroup> {
        let executions = s.executions(self).iter().filter(|e| {
            let id = detail(e).and_then(|d| d.summary.as_ref()).map(|s| s.execution_id.as_str());
            self.matches_scope(scope, id)
        });
        let snapshots: Vec<_> = executions.flat_map(|e| &e.traceability).flat_map(|p| p.snapshots.iter().cloned()).collect();
        traceability::groups(&snapshots)
            .into_iter()
            .map(|g| (g.title.into(), g.rows.into_iter().map(|r| (r.label, r.value)).collect()))
            .collect()
    }

    fn record_schema(&self, r: &CapturedRecord) -> Option<&RecordSchema> {
        let (e, _) = self.schemas.get(r.scope.as_ref()?.execution_id.as_deref()?)?;
        detail(e)?.schemas.as_ref()?.records.iter().find(|s| s.record_type == r.record_type && s.schema_version == r.schema_version)
    }

    pub fn record_label(&self, r: &CapturedRecord) -> String {
        let message = records::message(r);
        if !message.is_empty() {
            return message.into();
        }
        self.record_schema(r)
            .map(|schema| label(&schema.metadata))
            .filter(|s| !s.is_empty())
            .map_or_else(|| format::title(r.record_type.rsplit('.').next().unwrap_or("Record")), str::to_owned)
    }

    pub fn record_details(&self, r: &CapturedRecord) -> records::Details {
        let execution = r.scope.as_ref().and_then(|s| s.execution_id.as_deref());
        let run = execution.and_then(|id| self.schemas.get(id));
        let alike =
            |o: &&CapturedRecord| o.record_type == r.record_type && o.scope.as_ref().and_then(|s| s.execution_id.as_deref()) == execution;
        let (mut previous, mut number, mut count) = (None::<&CapturedRecord>, 1, 0);
        for other in self.capture.records.iter().flat_map(|p| &p.records).filter(alike) {
            count += 1;
            if other.sequence < r.sequence {
                number += 1;
                previous = previous.filter(|p| p.sequence > other.sequence).or(Some(other));
            }
        }
        let decode = |r: &CapturedRecord| {
            let (e, schemas) = run?;
            schemas.get_or_init(|| records::Schemas::new(&e.schemas)).as_ref().ok()?.decode(r).ok()
        };
        let payload = decode(r);
        let before = previous.and_then(decode);
        let source = records::Decoded {
            record: r,
            schema: self.record_schema(r),
            payload: payload.as_ref(),
        };
        let place = records::Place {
            previous: previous.map(|p| records::Decoded {
                record: p,
                schema: self.record_schema(p),
                payload: before.as_ref(),
            }),
            number,
            count,
            execution: run.and_then(|(e, _)| detail(e)),
            steps: run.and_then(|(e, _)| e.steps.as_ref()).map_or(&[], |s| &s.steps),
            offset: time::UtcOffset::UTC,
        };
        records::details(&source, &place)
    }
}

pub struct Artifact<'a> {
    pub metadata: &'a ArtifactMetadata,
    pub index: Option<usize>,
    pub name: String,
    pub kind: Option<&'static str>,
    pub mime: String,
}

impl<'a> Subject<'a> {
    pub fn executions(self, r: &Report<'a>) -> &'a [ReportExecution] {
        self.execution.map_or(r.capture.executions.as_slice(), std::slice::from_ref)
    }

    pub fn sections(self, r: &Report<'a>) -> std::collections::BTreeSet<cycle::Section> {
        use cycle::Section::*;
        use document_frame_frame::Kind as Frame;
        let mut sections = cycle::sections(self.document.into_iter().flat_map(|d| &d.frames).filter_map(|f| {
            Some(match f.frame.as_ref()?.kind.as_ref()? {
                Frame::Card(card) => match card.body.as_ref()?.kind.as_ref()? {
                    document_card_body::Kind::Owner(o) if !scoped_evidence(card) => o.kind(),
                    _ => DocumentCardKind::Text,
                },
                Frame::Warning(_) => DocumentCardKind::Text,
                Frame::Binding(b) if matches!(b.result.as_ref()?.kind, Some(document_binding_result::Kind::Failure(_))) => {
                    DocumentCardKind::Text
                }
                _ => return None,
            })
        }));
        if self.document.is_some() && sections.is_empty() {
            sections.insert(Report);
        }
        if self.execution.and_then(|e| e.steps.as_ref()).is_some_and(|s| !s.steps.is_empty() || !s.criteria.is_empty()) {
            sections.insert(StepsAndCriteria);
        }
        if self.notes(r).next().is_some() {
            sections.insert(Notes);
        }
        if r.capture
            .artifacts
            .iter()
            .filter_map(|a| a.metadata.as_ref())
            .any(|m| self.includes(m.scope.as_ref().and_then(|s| s.execution_id.as_deref())))
        {
            sections.insert(Files);
        }
        if r.capture.records.iter().any(|p| !p.records.is_empty()) {
            sections.insert(Records);
        }
        if self.execution.is_some() || self.executions(r).iter().any(|e| e.traceability.iter().any(|p| !p.snapshots.is_empty())) {
            sections.insert(Traceability);
        }
        sections
    }

    pub fn notes(self, r: &Report<'a>) -> impl Iterator<Item = &'a evidence::OperatorNote> + use<'a> {
        r.capture
            .notes
            .iter()
            .flat_map(|p| &p.notes)
            .filter(move |n| self.includes(n.scope.as_ref().and_then(|v| v.execution_id.as_deref())))
    }

    /// The columns and rows of Steps & Criteria. A message follows its row as a row of its own.
    pub fn steps(self, r: &Report<'a>) -> (Vec<&'static str>, Vec<Vec<Quantity>>) {
        let executions = self.executions(r);
        let rows = executions.iter().filter_map(|e| e.steps.as_ref()).flat_map(|steps| cycle::step_rows(steps, None)).collect::<Vec<_>>();
        let limited = cycle::limited(&rows);
        let judged = if limited { &["Value", "Limits"][..] } else { &[] };
        let rows = rows.into_iter().flat_map(|row| {
            let judged = limited.then_some([row.value, row.limits]).into_iter().flatten();
            let cells = [row.label.into(), row.status.label().into()].into_iter().chain(judged).chain([row.duration.unwrap_or_default()]);
            let message = (!row.message.is_empty()).then(|| vec![row.message.into()]);
            std::iter::once(cells.collect()).chain(message)
        });
        ([&["Name", "Result"], judged, &["Duration"]].concat(), rows.collect())
    }

    pub fn includes(self, id: Option<&str>) -> bool {
        self.case.is_none()
            || self.execution.and_then(detail).and_then(|d| d.summary.as_ref()).is_some_and(|s| Some(s.execution_id.as_str()) == id)
    }
    pub fn heading(self, index: usize) -> String {
        match (index, self.execution) {
            (0, _) => self.label.into(),
            (_, None) => format!("Case {index} · {}", self.label),
            _ => format!("Execution {index} · {}", self.label),
        }
    }
    pub fn progress(self, report: &Report) -> String {
        if let Some(e) = self.execution.and_then(detail) {
            let steps = self.execution.and_then(|e| e.steps.as_ref()).map_or(&[][..], |p| p.steps.as_slice());
            return [
                cycle::progress(e, steps, None).to_string(),
                date(e.started_at),
                e.outcome.as_ref().and_then(cycle::outcome).map_or("", |(_, reason)| reason).into(),
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        }
        if self.case.is_some() {
            return "This case has not run yet.".into();
        }
        let sealed = report
            .capture
            .cases
            .iter()
            .filter_map(|c| c.detail.as_ref()?.value.as_ref()?.summary.as_ref())
            .filter(|c| cycle::sealed_case(c.status()))
            .count();
        format!("{sealed} of {} cases sealed", report.capture.cases.len())
    }
    pub fn document(self) -> Result<Option<document::Document<'a>>, &'static str> {
        let mut doc = self.document.map(|d| document::assemble(std::slice::from_ref(d))).transpose()?;
        if let Some(doc) = &mut doc {
            doc.nodes.retain_mut(report_node)
        }
        Ok(doc)
    }
}

fn scoped_evidence(card: &DocumentCard) -> bool {
    use DocumentCardKind::*;
    card.scope.as_ref().is_some_and(|s| s.template_id.is_some() || s.case_id.is_some())
        && matches!(card.body.as_ref().and_then(|b| b.kind.as_ref()), Some(document_card_body::Kind::Owner(o)) if matches!(o.kind(), Records | Artifacts | Media | Traceability))
}

fn report_node(node: &mut document::Node) -> bool {
    match node {
        document::Node::Section { loading: true, .. } | document::Node::Section { unavailable: Some(_), .. } => true,
        document::Node::Section { children, .. } | document::Node::Grid { children, .. } => {
            children.retain_mut(report_node);
            !children.is_empty()
        }
        document::Node::Card { source, binding, .. } => {
            scoped_evidence(source)
                || !matches!(source.body.as_ref().and_then(|b|b.kind.as_ref()),Some(document_card_body::Kind::Owner(o)) if o.kind()!=DocumentCardKind::Plot)
                || matches!(binding.result.as_ref().and_then(|b| b.kind.as_ref()), Some(document_binding_result::Kind::Failure(_)))
        }
    }
}

pub fn matches_record(r: &CapturedRecord, query: &str) -> bool {
    [records::message(r), records::level(r), &r.source, &r.record_type].iter().any(|s| s.to_lowercase().contains(query))
}

pub fn prompt(p: &PromptView) -> Option<Vec<String>> {
    let instance = p.prompt.as_ref()?;
    let d = instance.definition.as_ref()?;
    let mut answers = vec![];
    if let Some(r) = &p.response {
        let action = d.actions.iter().find(|a| a.identifier == r.action).or_else(|| d.actions.get(r.action.parse::<usize>().ok()?));
        answers.push(action.map_or_else(|| if r.accepted { "Accepted".into() } else { "Declined".into() }, |a| a.label.clone()));
        if let Some(values) = &r.values {
            for (name, v) in &values.values {
                let label = d
                    .fields
                    .iter()
                    .filter_map(|f| f.metadata.as_ref())
                    .find(|m| &m.identifier == name)
                    .map_or_else(|| format::title(name), |m| m.label.clone());
                answers.push(format!("{label}: {}", format::value(v, None)))
            }
            answers[1..].sort();
        }
    } else {
        answers.push("Unanswered".into())
    }
    Some(vec![
        date(instance.created_at),
        label(&d.metadata).into(),
        d.message.clone(),
        answers.join(" · "),
        p.response.as_ref().map_or_else(String::new, |r| r.responder.clone()),
    ])
}

/// A traceability section's title and its rows of (label, unit, value).
pub type TraceGroup = (String, Vec<(String, Quantity)>);

pub struct Chart<'a> {
    pub context: Option<&'a dokime_protocol::model::Value>,
    pub plot: dokime_plots::Plot,
    pub statistics: dokime_plots::legend::Statistics,
    /// What the x axis carries.
    pub x_key: &'a str,
}

pub fn chart<'a>(
    notes: impl Iterator<Item = &'a evidence::OperatorNote>, e: Option<&'a ReportExecution>,
    cycle_plots: Option<&'a plots::SnapshotsListResponse>, definition: &DocumentPlotDefinition, id: Option<&str>,
    theme: &dokime_plots::Theme,
) -> Result<Chart<'a>, String> {
    use crate::plots;
    let descriptor = plots::descriptor(definition).ok_or("Plot Unavailable · Data was not saved with the report.")?;
    let key = definition.request.as_ref().and_then(|r| r.plot_id.as_deref()).or(id).ok_or("Missing Plot Binding")?;
    let envelope = e
        .map_or(cycle_plots, |e| e.plots.as_ref())
        .and_then(|p| p.envelopes.iter().find(|v| v.plot_id == key))
        .ok_or("Plot Unavailable · Data was not saved with the report.")?;
    let data = envelope.payload.as_ref().ok_or("Plot Unavailable")?;
    if let Some((_, reason)) = plots::placeholder(data) {
        return Err(format!("Plot Unavailable · {reason}"));
    }
    let mut plot =
        plots::project(&descriptor, envelope, definition.presentation.as_ref().and_then(|p| p.x_format.as_ref()), None, theme, |_, _| {
            None
        })?;
    if let Some(frame) = &data.frame {
        play_samples(&mut plot, frame);
    }
    let mut markers = plots::note_markers(notes, theme);
    for page in e.into_iter().flat_map(|e| &e.prompts) {
        markers.extend(plots::prompt_markers(&page.prompts, theme));
    }
    if data.x_key == "elapsed_s" {
        use dokime_plots::Plot;
        let axes = match &mut plot {
            Plot::Xy(p) => Some(&mut p.axes),
            Plot::TimeSeries(p) => Some(&mut p.axes),
            Plot::Contour(p) => Some(&mut p.axes),
            _ => None,
        };
        if let Some(axes) = axes {
            if axes.time_origin.is_none()
                && let Some(t) = e.and_then(detail).and_then(|d| d.started_at)
            {
                axes.time_origin = Some(dokime_plots::TimeAxis {
                    zero: 0.,
                    epoch_offset: t.seconds as f64 + f64::from(t.nanos) / 1e9,
                });
            }
            axes.x_label = if axes.time_origin.is_some() { "Time" } else { "Elapsed Time" }.into();
            axes.x_unit = "s".into();
        }
    }
    plots::add_markers(&mut plot, &markers);
    let statistics = plots::statistics(&descriptor, data);
    Ok(Chart {
        plot,
        statistics,
        context: data.context.as_ref(),
        x_key: &data.x_key,
    })
}

fn play_samples(plot: &mut dokime_plots::Plot, frame: &plots::PlotFrame) {
    use dokime_plots::{GridChart, GridFrame, Plot};
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};
    let instant = |s: &str| OffsetDateTime::parse(s, &Rfc3339).ok();
    match plot {
        Plot::Xy(x) if x.times.is_empty() => {
            let Some(column) = frame.series.iter().max_by_key(|s| s.instants.len()) else { return };
            if column.instants.len() == column.y.len()
                && let Some(start) = column.instants.first().and_then(|s| instant(s))
                && let Some(times) =
                    column.instants.iter().map(|s| Some((instant(s)? - start).as_seconds_f64())).collect::<Option<Vec<_>>>()
                && times.is_sorted()
            {
                x.times = times.into()
            }
        }
        Plot::HeatStrip(strip) if frame.series.iter().any(|s| !s.instants.is_empty()) => {
            let columns: HashMap<_, _> = strip.categories.iter().enumerate().map(|(i, c)| (c, i)).collect();
            let mut frames = std::collections::BTreeMap::new();
            for (row, c) in frame.series.iter().enumerate().take(strip.series.len()) {
                for ((key, y), time) in c.x.iter().zip(&c.y).zip(&c.instants) {
                    let Some(&col) = columns.get(&format::value(key, None)) else { continue };
                    let Some(t) = instant(time) else { continue };
                    let values = frames.entry(t).or_insert_with(|| vec![f64::NAN; columns.len() * strip.series.len()]);
                    values[row * columns.len() + col] = y.value.unwrap_or(f64::NAN);
                }
            }
            if frames.len() > 1 {
                *plot = Plot::GridChart(GridChart {
                    title: strip.title.clone(),
                    rows: strip.series.iter().map(|s| s.label.clone()).collect(),
                    columns: strip.categories.clone(),
                    scale: strip.scale,
                    selected: frames.len() - 1,
                    frames: frames
                        .into_iter()
                        .map(|(t, v)| GridFrame {
                            label: dokime_plots::GridLabel::Local((t.unix_timestamp_nanos() / 1_000_000) as i64),
                            values: v.into(),
                            highlights: vec![],
                        })
                        .collect(),
                });
            }
        }
        _ => (),
    }
}

pub fn samples(plot: &dokime_plots::Plot) -> usize {
    use dokime_plots::Plot;
    match plot {
        Plot::Xy(x) => x.y.iter().map(|t| t.x.len().min(t.y.len())).max().unwrap_or(0),
        Plot::GridChart(g) => g.frames.len(),
        _ => 0,
    }
}

pub fn playback(plot: &dokime_plots::Plot, start: usize, seconds: f64) -> usize {
    if let dokime_plots::Plot::Xy(x) = plot
        && let Some(t) = x.times.get(start)
    {
        x.times.partition_point(|v| *v <= t + seconds).saturating_sub(1)
    } else {
        start + seconds as usize
    }
}

pub fn grid(widths: &[u32]) -> String {
    if widths.is_empty() {
        return "repeat(12,minmax(0,1fr))".into();
    }
    widths.iter().map(|w| format!("minmax(0,{w}fr)")).collect::<Vec<_>>().join(" ")
}

pub fn span(node: &document::Node, tracks: u32) -> String {
    let ([base, sm, md, lg, xl], rows) = node.span(tracks);
    format!("--base:{base};--sm:{sm};--md:{md};--lg:{lg};--xl:{xl};grid-row:span {rows}")
}

pub fn table(rows: &[std::collections::BTreeMap<&str, Quantity>]) -> (Vec<String>, Vec<Vec<Quantity>>) {
    let columns = rows.iter().flat_map(|r| r.keys().copied()).collect::<std::collections::BTreeSet<_>>();
    let values = rows.iter().map(|r| columns.iter().map(|k| r.get(k).cloned().unwrap_or_default()).collect()).collect();
    (columns.iter().map(|k| format::title(k)).collect(), values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{CriterionCheck, EvidenceScope, Prompt, PromptAction, Value};
    fn fixture() -> ReportCapture {
        let mut capture = ReportCapture::default();
        capture.report.get_or_insert_default().test_execution_id = Some("run".into());
        capture.cycle.get_or_insert_default().cycle.get_or_insert_default().result.get_or_insert_default().status =
            ResultStatus::Passed as i32;
        let mut case = ReportCase::default();
        case.detail.get_or_insert_default().value.get_or_insert_default().summary.get_or_insert_default().case_id = "case".into();
        capture.cases.push(case);
        let mut execution = ReportExecution::default();
        let d = execution.detail.get_or_insert_default().execution.get_or_insert_default();
        d.summary = Some(ExecutionSummary {
            execution_id: "run".into(),
            case_id: "case".into(),
            ..Default::default()
        });
        d.schemas.get_or_insert_default().digest = Sha256::digest([]).to_vec();
        capture.executions.push(execution);
        capture
    }

    #[test]
    fn empty_traceability_belongs_to_the_execution() {
        let capture = fixture();
        let report = Report::open(&capture).unwrap();
        let execution = report.subjects[report.selected];
        assert!(report.trace(execution, None).is_empty());
        assert!(execution.sections(&report).contains(&cycle::Section::Traceability));
        assert!(!report.subjects[0].sections(&report).contains(&cycle::Section::Traceability));
    }

    #[test]
    fn subject_selects_navigation_and_records_without_case_tags() {
        let mut c = fixture();
        let run = c.executions[0].detail.as_mut().unwrap().execution.as_mut().unwrap();
        run.outcome = Some(ExecutionOutcome {
            attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome {
                termination: dokime_protocol::model::Termination::Stopped as i32,
                reason: "Stopped: Dokime Closed".into(),
            })),
        });
        c.appearance.get_or_insert_default().appearance = Some(AppearanceSnapshot {
            app_name: "Example Lab".into(),
            logos: vec![AppearanceLogo {
                variant: LogoVariant::TransparentOnLight as i32,
                data_uri: "data:image/svg+xml;base64,PHN2Zy8+".into(),
            }],
            ..Default::default()
        });
        c.records.push(evidence::RecordsListResponse {
            records: vec![CapturedRecord {
                scope: Some(EvidenceScope {
                    execution_id: Some("run".into()),
                    ..Default::default()
                }),
                message: Some("Reading Saved".into()),
                ..Default::default()
            }],
            ..Default::default()
        });
        let r = Report::open(&c).unwrap();
        assert_eq!(r.selected, 1);
        assert_eq!(r.subjects[1].status, "Stopped");
        assert_eq!(r.subjects[1].progress(&r), "Stopped: Dokime Closed");
        assert_eq!(r.brand, "Example Lab");
        assert!(r.logo(false).unwrap().starts_with("data:image/"));
        let rows = r.records(r.subjects[1], None);
        let mut scope = EvidenceScope {
            case_id: Some("case".into()),
            ..Default::default()
        };
        assert_eq!(r.records(r.subjects[0], Some(&scope)), rows);
        scope.template_id = Some("other".into());
        assert!(r.records(r.subjects[0], Some(&scope)).is_empty());
        assert!(matches_record(rows[0], "saved"));
        assert!(!matches_record(rows[0], "missing"));
        c.report.as_mut().unwrap().test_execution_id = None;
        c.document = Some(Default::default());
        c.executions[0].document = Some(Default::default());
        let r = Report::open(&c).unwrap();
        assert_eq!(r.selected, 0);
        assert_eq!(r.subjects[0].status, "Passed");
        assert!(r.subjects.iter().all(|s| s.document().is_err()));
        c.executions[0].detail.as_mut().unwrap().execution.as_mut().unwrap().schemas.as_mut().unwrap().digest[0] ^= 1;
        assert!(matches!(Report::open(&c), Err("Frozen Schema Digest Mismatch")));
    }

    #[test]
    fn file_chunks_are_verified_once_and_missing_bytes_have_no_link() {
        let mut c = fixture();
        let mut file = ReportFile::default();
        let reference = file.file.get_or_insert_default();
        reference.length = 3;
        reference.sha256 = Sha256::digest([1, 2, 3]).to_vec();
        reference.metadata.get_or_insert_default().media_type = "image/png".into();
        for linked in [true, true, false] {
            c.artifacts.push(content::ArtifactsGetResponse {
                metadata: Some(ArtifactMetadata {
                    filename: "sample".into(),
                    ..Default::default()
                }),
                file: linked.then(|| reference.clone()),
                ..Default::default()
            })
        }
        file.reads = [vec![1], vec![2, 3]].map(|data| FilesReadResponse { data, ..Default::default() }).into();
        c.files.push(file);
        let r = Report::open(&c).unwrap();
        let files = r.artifacts(r.subjects[0], None);
        assert_eq!(files[0].mime, "image/png");
        assert_eq!(files.iter().map(|f| f.index).collect::<Vec<_>>(), [Some(0), Some(0), None]);
        c.files[0].reads[1].data.reverse();
        assert!(matches!(Report::open(&c), Err("Embedded File Digest Mismatch")));
    }

    #[test]
    fn frozen_plots_keep_categories_instants_and_exact_statistics() {
        use dokime_plots::{Plot, Theme};
        use dokime_protocol::model::{PlotKind, Value, value::Kind};
        use plots::*;
        let mut def = DocumentPlotDefinition::default();
        def.request.get_or_insert_default().plot_id = Some("sample".into());
        let mut execution = ReportExecution::default();
        let theme = Theme::light();
        assert!(chart(std::iter::empty(), Some(&execution), None, &def, None, &theme).is_err());
        let exact = 1_152_921_504_606_847_975;
        let mut data = PlotPayload {
            series: vec![PlotSeries {
                key: "reading".into(),
                ..Default::default()
            }],
            statistics: Some(PlotStatistics {
                columns: vec![PlotStatisticColumn {
                    id: "min".into(),
                    name: "Min".into(),
                    unit: "V".into(),
                }],
                rows: vec![PlotStatisticRow {
                    cells: vec![PlotStatisticCell {
                        value: Some(Value { kind: Some(Kind::UnsignedInteger(exact)) }),
                        unit: Some("mV".into()),
                    }],
                }],
            }),
            frame: Some(PlotFrame {
                mode: Some(PlotCartesianMode::Faceted as i32),
                series: vec![PlotColumn {
                    instants: vec!["1970-01-01T00:00:01Z".into(), "1970-01-01T00:00:03Z".into()],
                    y: vec![NullableNumber { value: Some(3.) }, NullableNumber { value: Some(9.) }],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let note = evidence::OperatorNote {
            created_at: Some(prost_types::Timestamp { seconds: 12, nanos: 500000000 }),
            message: "Check".into(),
            ..Default::default()
        };
        let mut timed = data.clone();
        timed.x_key = "timestamp".into();
        timed.frame.as_mut().unwrap().series[0].x = [10., 15.].map(|x| Value { kind: Some(Kind::Number(x)) }).into();
        def.request.as_mut().unwrap().plot_type = PlotKind::TimeSeries as i32;
        execution.plots.get_or_insert_default().envelopes = vec![PlotEnvelope {
            plot_id: "sample".into(),
            payload: Some(timed),
            ..Default::default()
        }];
        let expected = crate::plots::note_markers(std::iter::once(&note), &theme);
        let envelope = &execution.plots.as_ref().unwrap().envelopes[0];
        let descriptor = crate::plots::descriptor(&def).unwrap();
        let mut live = crate::plots::project(&descriptor, envelope, None, None, &theme, |_, _| None).unwrap();
        crate::plots::add_markers(&mut live, &expected);
        let Plot::TimeSeries(live) = live else { unreachable!() };
        assert_eq!(live.axes.markers[0].x, 12.5);
        let Plot::TimeSeries(series) = chart(std::iter::once(&note), Some(&execution), None, &def, None, &theme).unwrap().plot else {
            panic!()
        };
        assert_eq!(series.axes.markers, live.axes.markers);
        execution.detail.get_or_insert_default().execution.get_or_insert_default().started_at =
            Some(prost_types::Timestamp { seconds: 10, nanos: 0 });
        execution.plots.as_mut().unwrap().envelopes[0].payload.as_mut().unwrap().x_key = "elapsed_s".into();
        let Plot::TimeSeries(elapsed) = chart(std::iter::once(&note), Some(&execution), None, &def, None, &theme).unwrap().plot else {
            panic!()
        };
        assert_eq!(elapsed.axes.markers[0].x, 2.5);
        let mut cycle = ReportCapture {
            plots: execution.plots.take(),
            ..Default::default()
        };
        let overlay = cycle.plots.as_mut().unwrap().envelopes[0].payload.as_mut().unwrap();
        overlay.series_by = Some("Run".into());
        overlay.series[0].label = "Reading · Before #1".into();
        let charted = chart(std::iter::empty(), None, cycle.plots.as_ref(), &def, None, &theme).unwrap();
        let Plot::TimeSeries(series) = charted.plot else { panic!() };
        assert_eq!(series.y[0].label, "Reading · Before #1");
        assert_eq!(charted.statistics.rows[0].label, series.y[0].label);
        assert!(series.axes.time_origin.is_none());
        for kind in [PlotKind::Bar, PlotKind::Pie, PlotKind::HeatStrip, PlotKind::Xy, PlotKind::Trajectory] {
            def.request.as_mut().unwrap().plot_type = kind as i32;
            let x = if matches!(kind, PlotKind::Xy | PlotKind::Trajectory) { Kind::Number(2.) } else { Kind::Text("Category".into()) };
            data.frame.as_mut().unwrap().series[0].x = vec![Value { kind: Some(x) }; 2];
            execution.plots.get_or_insert_default().envelopes = vec![PlotEnvelope {
                plot_id: "sample".into(),
                payload: Some(data.clone()),
                ..Default::default()
            }];
            let chart = chart(std::iter::empty(), Some(&execution), None, &def, None, &theme).unwrap();
            assert_eq!(chart.statistics, crate::plots::statistics(&crate::plots::descriptor(&def).unwrap(), &data));
            assert_eq!(chart.statistics.rows[0].cells[0].unit, "mV");
            assert_eq!(chart.statistics.rows[0].cells[0].text, exact.to_string());
            assert_eq!(format::compact_decimal(&chart.statistics.rows[0].cells[0].text), "1.15292e+18");
            match chart.plot {
                Plot::Bar(b) => assert_eq!(b.categories, ["Category"]),
                Plot::Pie(p) => assert_eq!(p.slices[0].label, "Category"),
                Plot::Xy(ref x) => {
                    assert_eq!(x.y[0].x[0], 2.);
                    assert_eq!(playback(&chart.plot, 0, 1.5), 0);
                    assert_eq!(playback(&chart.plot, 0, 2.), 1);
                }
                Plot::GridChart(g) => {
                    assert_eq!(g.frames[0].values[0], 3.);
                    assert_eq!(g.frames[1].values[0], 9.);
                }
                _ => panic!(),
            }
        }
    }

    #[test]
    fn checks_show_their_values_and_limits_without_contradicting_the_verdict() {
        let check = |label: &str, value: Value, min: Option<Value>, max: Option<Value>, passed| JudgedCheck {
            check: Some(CriterionCheck {
                label: label.into(),
                value: Some(value),
                min,
                max,
                unit: "mV".into(),
                ..Default::default()
            }),
            passed,
        };
        let shown = |judged: &JudgedCheck| {
            let (value, limits) = cycle::judged(judged);
            let text = |quantity: Quantity| quantity.spans().iter().map(|span| span.text.replace('\u{a0}', " ")).collect::<String>();
            (text(value), text(limits))
        };
        let limit = |value: f64| Some(Value::from(value));
        for (value, min, max, passed, text, limits) in [
            (3.456, None, limit(20.), true, "3.46 mV", "≤ 20 mV"),
            // A Value Rounded Onto Its Limit Shows the Digits That Tell Them Apart, Whichever Side It Fell On.
            (20.0004, None, limit(20.), false, "20.0004 mV", "≤ 20 mV"),
            (20.000_000_000_4, None, limit(20.), false, "20.0000000004 mV", "≤ 20 mV"),
            (19.996, None, limit(19.996), true, "19.996 mV", "≤ 19.996 mV"),
            (0.1 + 0.2, None, limit(0.3), false, "0.30000000000000004 mV", "≤ 0.3 mV"),
            (0.3, None, limit(0.1 + 0.2), true, "0.30 mV", "≤ 0.3 mV"),
            (1.000_04e-7, None, limit(1e-7), false, "1.00004e-7 mV", "≤ 1e-7 mV"),
            (11.8, limit(11.8), limit(12.2), true, "11.80 mV", "11.8 to 12.2 mV"),
            (f64::NAN, limit(5.), None, false, "Not a Number", "≥ 5 mV"),
        ] {
            assert_eq!(shown(&check("Ripple", value.into(), min, max, passed)), (text.into(), limits.into()), "{value}");
        }
        let version = CriterionCheck {
            value: Some("1.4.2".into()),
            equals: Some("1.4.2".into()),
            ..Default::default()
        };
        assert_eq!(shown(&JudgedCheck { check: Some(version), passed: true }), ("1.4.2".into(), "= 1.4.2".into()));

        // One Check Is Its Criterion's Row; Several Are Rows of Their Own Under It.
        let ripple = check("Ripple", 3.5.into(), None, limit(20.), true);
        let sag = check("Sag", 4.5.into(), None, limit(4.), false);
        let criterion = |label: &str, ordinal, checks| ExecutionCriterion {
            metadata: Some(Metadata {
                label: label.into(),
                ..Default::default()
            }),
            ordinal,
            status: CriterionStatus::Failed as i32,
            checks,
            ..Default::default()
        };
        let mut steps = ExecutionsStepsResponse {
            criteria: vec![criterion("Noise", 0, vec![ripple.clone()]), criterion("Supply", 1, vec![ripple, sag])],
            ..Default::default()
        };
        let rows = cycle::step_rows(&steps, None);
        let lines = rows
            .iter()
            .map(|row| (row.label.as_str(), row.status.label(), row.limits.to_string().replace('\u{a0}', " ")))
            .collect::<Vec<_>>();
        let of = |label, status, limits: &str| (label, status, limits.to_owned());
        assert_eq!(
            lines,
            [
                of("Noise", "Failed", "≤ 20 mV"),
                of("Supply", "Failed", ""),
                of("\u{a0}\u{a0}\u{a0}\u{a0}Ripple", "Passed", "≤ 20 mV"),
                of("\u{a0}\u{a0}\u{a0}\u{a0}Sag", "Failed", "≤ 4 mV"),
            ]
        );
        assert!(cycle::limited(&rows));
        steps.criteria.iter_mut().for_each(|criterion| criterion.checks.clear());
        assert!(!cycle::limited(&cycle::step_rows(&steps, None)));
    }

    #[test]
    fn answers_and_criteria_show_display_labels_in_declared_order() {
        let p = PromptView {
            prompt: Some(PromptInstance {
                definition: Some(Prompt {
                    message: "Connect the Load".into(),
                    actions: vec![PromptAction {
                        identifier: "ok".into(),
                        label: "Continue".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            response: Some(PromptResponse {
                action: "ok".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(&prompt(&p).unwrap()[2..4], ["Connect the Load", "Continue"]);
        let steps = ExecutionsStepsResponse {
            criteria: [(2, CriterionStatus::Failed), (1, CriterionStatus::Passed)]
                .map(|(ordinal, status)| ExecutionCriterion {
                    ordinal,
                    status: status as i32,
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        assert_eq!(cycle::step_rows(&steps, None).iter().map(|r| r.status.label()).collect::<Vec<_>>(), ["Passed", "Failed"]);
    }
}
