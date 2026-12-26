/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Frozen Document Selection

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};

// Third Party Imports
use harmos_protocol::model::Declarations;
use prost::Message;

// Local Imports
use super::{append_parts, get::prepare_document};
use crate::host::{Context, cases, execution_state};
use crate::{Error, Result};
use dokime_protocol::host::{DocumentScope, PlannedCase};
use dokime_protocol::model::{
    Card, Document, EvidenceCard, EvidenceScope, Metadata, PlotKind, Section, Suites, TestCaseTemplate, card, origin,
};
use dokime_storage::{CycleRow, Execution, ExecutionCut, ExecutionState, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(crate) struct Run {
    pub cut: ExecutionCut,
    pub label: String,
}

#[derive(Default)]
pub(crate) struct Selection {
    pub document: Document,
    pub runs: Vec<Run>,
    pub scopes: BTreeMap<String, EvidenceScope>,
    pub cacheable: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn current_document(
    context: &Context, scope: &DocumentScope, reader: &Store, fixed: Option<&[ExecutionCut]>,
) -> Result<Selection> {
    let page = context.settings.page_items;
    if !scope.execution_id.is_empty() {
        let cut = match fixed {
            None => reader.cut(&scope.execution_id)?,
            Some([cut]) if cut.execution.identifier == scope.execution_id => cut.clone(),
            _ => return Err(Error::Invalid("Capture Document: Select the Execution in the Report Cut".into())),
        };
        if cut.execution.cycle != scope.cycle_id || !scope.case_id.is_empty() {
            return Err(Error::Invalid("Capture Document: Select the Execution in Its Own Cycle".into()));
        }
        let (case, mut label, _) = reader.execution_presentation(&scope.execution_id)?;
        if label.trim().is_empty()
            && !case.is_empty()
            && let Some((_, case)) = cases::storage::find(context, &case).await?
        {
            label = case.metadata.map(|metadata| metadata.label).unwrap_or_default();
        }
        let ordinal = reader
            .cycle_executions(&scope.cycle_id)?
            .iter()
            .position(|id| id == &scope.execution_id)
            .ok_or_else(|| Error::Invalid("Get Document: Refresh the Cycle's Executions".into()))?;
        let label = run_label(&cut.execution, &label, ordinal)?;
        let mut document = execution_document(&cut)?;
        append_parts::replay(reader, &cut, &mut document)?;
        let expanded = prepare_document(document, &[&cut], reader, page)?;
        return Ok(Selection {
            document: expanded.document,
            cacheable: cut.state == ExecutionState::Sealed,
            runs: vec![Run { cut, label }],
            ..Default::default()
        });
    }
    let sealed = execution_state::sealed(context, &scope.cycle_id).await?;
    let mut rows = reader.cycle_rows(&scope.cycle_id)?;
    let plan = cycle_plan(context, &scope.cycle_id, &mut rows).await?;
    let mut selected = cycle_document(scope, reader, &plan, &rows, fixed, page)?;
    selected.cacheable = sealed && selected.runs.iter().all(|run| run.cut.state == ExecutionState::Sealed);
    Ok(selected)
}

pub(super) fn cycle_document(
    scope: &DocumentScope, reader: &Store, plan: &[PlannedCase], rows: &[CycleRow], fixed: Option<&[ExecutionCut]>, page: usize,
) -> Result<Selection> {
    if !scope.case_id.is_empty() && !plan.iter().any(|case| case.case_id == scope.case_id) {
        return Err(Error::NotFound("Capture Document: Select a Case in This Cycle".into()));
    }
    let mut runs = Vec::new();
    for (ordinal, row) in rows.iter().enumerate() {
        let execution = &row.snapshot.execution;
        if template_id(execution).is_none() || (!scope.case_id.is_empty() && row.case_id != scope.case_id) {
            continue;
        }
        let cut = if let Some(fixed) = fixed {
            let Some(cut) = fixed.iter().find(|cut| cut.execution.identifier == execution.identifier) else {
                continue;
            };
            cut.clone()
        } else {
            let (state, frontier) = reader.frontier(&execution.identifier)?;
            ExecutionCut {
                execution: execution.clone(),
                state,
                frontier,
                seal: row.snapshot.seal.clone(),
            }
        };
        runs.push(Run {
            cut,
            label: run_label(execution, &row.label, ordinal)?,
        });
    }
    let mut selected = Selection { runs, ..Default::default() };
    selected.document.metadata = Some(Metadata::new("default", "Cycle Report"));
    let mut seen = BTreeSet::new();
    // Unplanned Executions Follow the Plan in Admission Order.
    let admitted = selected.runs.iter().filter_map(|run| template_id(&run.cut.execution));
    for id in plan.iter().map(|case| case.template_id.as_str()).chain(admitted) {
        if !seen.insert(id) {
            continue;
        }
        let runs = selected.runs.iter().filter(|run| template_id(&run.cut.execution) == Some(id)).collect::<Vec<_>>();
        let Some(newest) = runs.last() else { continue };
        let Some(mut document) = template(&newest.cut.execution)?.and_then(|template| template.cycle_document) else { continue };
        name_sections(&mut document.sections, id);
        let cuts = runs.iter().map(|run| &run.cut).collect::<Vec<_>>();
        let mut expanded = prepare_document(document, &cuts, reader, page)?;
        let scope = EvidenceScope {
            template_id: Some(id.into()),
            ..evidence_scope(scope)
        };
        let mut pending = expanded.document.sections.iter_mut().collect::<Vec<_>>();
        while let Some(section) = pending.pop() {
            scope_cards(&mut section.cards, &scope, &runs, &mut selected.scopes);
            pending.extend(&mut section.sections);
        }
        contribute(&mut selected.document.sections, expanded.document.sections);
    }
    for (id, label, kind) in [
        ("events", "Records", EvidenceCard::Records),
        ("artifacts", "Artifacts", EvidenceCard::Artifacts),
        ("media", "Media", EvidenceCard::Media),
        ("traceability", "Traceability", EvidenceCard::Traceability),
    ] {
        contribute(
            &mut selected.document.sections,
            vec![Section {
                metadata: Some(Metadata::new(format!("cycle.{id}"), label)),
                cards: vec![Card {
                    metadata: Some(Metadata::new(format!("cycle.{id}.list"), label)),
                    body: Some(card::Body::Evidence(kind as i32)),
                    ..Default::default()
                }],
                ..Default::default()
            }],
        );
    }
    Ok(selected)
}

pub(super) fn execution_document(cut: &ExecutionCut) -> Result<Document> {
    Ok(template(&cut.execution)?.and_then(|template| template.execution_document).unwrap_or_else(|| Document {
        metadata: Some(Metadata::new("execution", "Execution Report")),
        ..Default::default()
    }))
}

pub(crate) fn template_id(execution: &Execution) -> Option<&str> {
    match execution.origin.as_ref()?.kind.as_ref()? {
        origin::Kind::PluginRun(run) => Some(&run.template),
        _ => None,
    }
}

pub(crate) async fn cycle_plan(context: &Context, cycle: &str, rows: &mut [CycleRow]) -> Result<Vec<PlannedCase>> {
    let bound = rows.iter().map(|row| row.case_id.clone()).collect();
    let plan = cases::storage::list(context, cycle, &bound).await?;
    for row in rows.iter_mut().filter(|row| row.label.trim().is_empty()) {
        if let Some(metadata) = plan.iter().find(|case| case.case_id == row.case_id).and_then(|case| case.metadata.as_ref()) {
            row.label.clone_from(&metadata.label);
        }
    }
    Ok(plan)
}

pub(crate) fn run_label(execution: &Execution, label: &str, ordinal: usize) -> Result<String> {
    let label = if !label.trim().is_empty() {
        label.to_owned()
    } else {
        template(execution)?
            .and_then(|template| template.metadata)
            .map(|metadata| metadata.label)
            .filter(|label| !label.trim().is_empty())
            .unwrap_or_else(|| "Run".into())
    };
    Ok(format!("{label} #{}", ordinal + 1))
}

pub(crate) fn evidence_scope(scope: &DocumentScope) -> EvidenceScope {
    EvidenceScope {
        cycle_id: Some(scope.cycle_id.clone()),
        case_id: (!scope.case_id.is_empty()).then(|| scope.case_id.clone()),
        execution_id: (!scope.execution_id.is_empty()).then(|| scope.execution_id.clone()),
        ..Default::default()
    }
}

/* === Private Functions === */

fn template(execution: &Execution) -> Result<Option<TestCaseTemplate>> {
    let Some(id) = template_id(execution) else { return Ok(None) };
    let catalog = Declarations::decode(execution.catalog.as_slice())?;
    for section in catalog.sections.iter().filter(|section| section.r#type == "dokime.model.v1.Suites") {
        let suites = Suites::decode(section.payload.as_slice())?;
        if let Some(template) = suites
            .suites
            .into_iter()
            .flat_map(|suite| suite.templates)
            .find(|template| template.metadata.as_ref().is_some_and(|metadata| metadata.identifier == id))
        {
            return Ok(Some(template));
        }
    }
    Ok(None)
}

fn name_sections(sections: &mut [Section], parent: &str) {
    for (index, section) in sections.iter_mut().enumerate() {
        let position = format!("{parent}.section-{index}");
        let metadata = section.metadata.get_or_insert_default();
        if metadata.identifier.is_empty() {
            metadata.identifier.clone_from(&position);
        }
        name_sections(&mut section.sections, &position);
    }
}

fn contribute(target: &mut Vec<Section>, sections: Vec<Section>) {
    for mut section in sections {
        let id = &section.metadata.as_ref().unwrap().identifier;
        if let Some(first) = target.iter_mut().find(|first| first.metadata.as_ref().is_some_and(|metadata| metadata.identifier == *id)) {
            first.cards.extend(section.cards);
            contribute(&mut first.sections, section.sections);
        } else {
            let children = std::mem::take(&mut section.sections);
            contribute(&mut section.sections, children);
            target.push(section);
        }
    }
}

fn component(id: &str) -> String {
    id.replace('%', "%25").replace('/', "%2F")
}

fn scope_cards(cards: &mut Vec<Card>, scope: &EvidenceScope, runs: &[&Run], scopes: &mut BTreeMap<String, EvidenceScope>) {
    let template = component(scope.template_id.as_deref().unwrap());
    for mut card in std::mem::take(cards) {
        if let Some(card::Body::Arrangement(layout)) = &mut card.body {
            scope_cards(&mut layout.cards, scope, runs, scopes);
            cards.push(card);
            continue;
        }
        let id = &mut card.metadata.get_or_insert_default().identifier;
        *id = format!("{template}/{}", component(id));
        if let Some(card::Body::Plot(plot)) = &mut card.body {
            let metadata = plot.metadata.get_or_insert_default();
            metadata.identifier = format!("{template}/{}", component(&metadata.identifier));
            if plot.pareto
                || matches!(
                    PlotKind::try_from(plot.kind),
                    Ok(PlotKind::Pie | PlotKind::Contour | PlotKind::GridChart | PlotKind::HeatStrip)
                )
            {
                for run in runs {
                    let execution = &run.cut.execution.identifier;
                    let suffix = format!("/{}", component(execution));
                    let mut copy = card.clone();
                    let metadata = copy.metadata.get_or_insert_default();
                    metadata.identifier.push_str(&suffix);
                    if let Some(card::Body::Plot(plot)) = &mut copy.body {
                        let title = plot.metadata.get_or_insert_default();
                        title.identifier.push_str(&suffix);
                        title.label.push_str(&format!(" · {}", run.label));
                        metadata.label.clone_from(&title.label);
                    }
                    scopes.insert(
                        metadata.identifier.clone(),
                        EvidenceScope {
                            execution_id: Some(execution.clone()),
                            ..Default::default()
                        },
                    );
                    cards.push(copy);
                }
                continue;
            }
        }
        scopes.insert(id.clone(), scope.clone());
        cards.push(card);
    }
}

/* === Tests === */
