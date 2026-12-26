/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Report Layouts: an Execution's Document in Terms of the Reporting Tables, for a Store to Draw as Its Own Reports

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::Declarations;
use prost::Message;
use serde_json::{Value, json};

// Local Imports
use crate::Result;
use dokime_protocol::model::{
    Aggregate, Card, DataExpression, Document, EvidenceCard, PlotKind, Section, Suites, card, data_expression, origin,
};
use dokime_storage::{ExecutionCut, frozen_schemas};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Document as a Report Layout: Its Identity, Label and Pages.
pub struct Layout {
    pub identifier: String,
    pub label: String,
    pub layout: Value,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Layout of the Template's Execution Document.
///
/// A page per top-level section holds that section's cards and those of its nested sections. Time series become line
/// visuals and XY plots scatter visuals over the table of the stream or record they plot; record cards become table
/// visuals; summary tiles over an aggregated field become card visuals. Cards with no reporting table behind them are
/// left out. The last page, Results, lists the steps, criteria and checks of every run.
pub fn layouts(cut: &ExecutionCut) -> Result<Vec<Layout>> {
    let catalog = Declarations::decode(cut.execution.catalog.as_slice())?;
    let template = match cut.execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
        Some(origin::Kind::PluginRun(run)) => run.template.clone(),
        _ => return Ok(Vec::new()),
    };
    let records = frozen_schemas(&cut.execution.catalog)?.records.into_iter().map(|record| record.record_type).collect::<Vec<_>>();
    let mut layouts = Vec::new();
    for section in catalog.sections.iter().filter(|section| section.r#type == "dokime.model.v1.Suites") {
        for template in Suites::decode(section.payload.as_slice())?
            .suites
            .into_iter()
            .flat_map(|suite| suite.templates)
            .filter(|declared| declared.metadata.as_ref().is_some_and(|metadata| metadata.identifier == template))
        {
            let owner = template.metadata.unwrap_or_default();
            if let Some(document) = template.execution_document {
                let metadata = document.metadata.clone().unwrap_or_default();
                layouts.push(Layout {
                    identifier: format!("{}/{}", owner.identifier, metadata.identifier),
                    label: if metadata.label.is_empty() { owner.label } else { metadata.label },
                    layout: layout(&document, &records),
                });
            }
        }
    }
    Ok(layouts)
}

/// A Record Type or Stream as Part of a Reporting Table Name: Lowercase Letters, Digits and Underscores.
pub fn table_name(source: &str) -> String {
    source.chars().map(|letter| if letter.is_ascii_alphanumeric() { letter.to_ascii_lowercase() } else { '_' }).collect()
}

/* === Private Functions === */

fn layout(document: &Document, records: &[String]) -> Value {
    let mut pages = document
        .sections
        .iter()
        .filter_map(|section| {
            let mut visuals = Vec::new();
            cards(section, records, &mut visuals);
            let label = section.metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default();
            (!visuals.is_empty()).then(|| json!({ "label": label, "visuals": visuals }))
        })
        .collect::<Vec<_>>();
    let results = [("steps", "Steps"), ("criteria", "Criteria"), ("checks", "Checks")].map(|(name, label)| table(name, label));
    pages.push(json!({ "label": "Results", "visuals": results }));
    json!({ "pages": pages })
}

fn cards(section: &Section, records: &[String], visuals: &mut Vec<Value>) {
    for card in section.leaf_cards() {
        visuals.extend(visual(card, records));
    }
    for nested in &section.sections {
        cards(nested, records, visuals);
    }
}

fn table(name: &str, label: &str) -> Value {
    json!({ "kind": "table", "label": label, "table": name })
}

/// The Visuals One Card Becomes.
fn visual(card: &Card, records: &[String]) -> Vec<Value> {
    let label = card.metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default();
    match card.body.as_ref() {
        Some(card::Body::Plot(plot)) => {
            let label = plot.metadata.as_ref().map(|metadata| metadata.label.clone()).filter(|label| !label.is_empty()).unwrap_or(label);
            let kind = match PlotKind::try_from(plot.kind) {
                Ok(PlotKind::TimeSeries) => "line",
                Ok(PlotKind::Xy | PlotKind::Trajectory) => "scatter",
                _ => return Vec::new(),
            };
            let x = plot.x.as_ref().and_then(column);
            // Traces Over the Same Table Share a Visual; Each Other Table Gets Its Own.
            let mut grouped = Vec::<(String, Vec<String>)>::new();
            for (table, y) in plot.traces.iter().filter_map(|trace| trace.y.as_ref().and_then(column)) {
                match grouped.iter_mut().find(|(own, _)| *own == table) {
                    Some((_, ys)) => ys.push(y),
                    None => grouped.push((table, vec![y])),
                }
            }
            grouped
                .into_iter()
                .filter_map(|(table, y)| {
                    let x = match (&x, kind) {
                        (Some((own, x)), _) if *own == table => x.clone(),
                        (_, "line") => "source_time".into(),
                        _ => return None,
                    };
                    Some(json!({ "kind": kind, "label": label, "table": table, "x": x, "y": y }))
                })
                .collect()
        }
        Some(card::Body::Evidence(kind)) => match EvidenceCard::try_from(*kind) {
            Ok(EvidenceCard::Records) => records.iter().map(|record| table(&format!("record_{}", table_name(record)), record)).collect(),
            _ => Vec::new(),
        },
        Some(card::Body::Summary(summary)) => summary
            .tiles
            .iter()
            .filter_map(|tile| {
                let Some(data_expression::Kind::Aggregate(aggregate)) = tile.value.as_ref().and_then(|value| value.kind.as_ref()) else {
                    return None;
                };
                let function = match Aggregate::try_from(aggregate.kind).ok()? {
                    Aggregate::Count => "count",
                    Aggregate::Sum => "sum",
                    Aggregate::Min => "min",
                    Aggregate::Max => "max",
                    Aggregate::Mean => "average",
                    Aggregate::Median => "median",
                    Aggregate::Stddev => "deviation",
                    _ => return None,
                };
                let (table, column) = aggregate.input.as_deref().and_then(column)?;
                let label = tile.metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default();
                Some(json!({ "kind": "card", "label": label, "table": table, "column": column, "aggregate": function }))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The Reporting Table and Column a Stream or Record Field Lands In.
fn column(expression: &DataExpression) -> Option<(String, String)> {
    let (prefix, reference) = match expression.kind.as_ref()? {
        data_expression::Kind::Stream(reference) => ("stream", reference),
        data_expression::Kind::Record(reference) => ("record", reference),
        _ => return None,
    };
    Some((format!("{prefix}_{}", table_name(&reference.identifier)), reference.field.replace('.', "_")))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use dokime_protocol::model::{
        Card, DataExpression, Document, EvidenceCard, FieldReference, Metadata, Plot, PlotKind, Section, Trace, card, data_expression,
    };

    use super::layout;

    #[test]
    fn documents_lay_out_over_the_reporting_tables() {
        let field = |identifier: &str, field: &str| DataExpression {
            kind: Some(data_expression::Kind::Stream(FieldReference {
                identifier: identifier.into(),
                field: field.into(),
            })),
            ..Default::default()
        };
        let plot = Plot {
            kind: PlotKind::TimeSeries as i32,
            traces: vec![
                Trace {
                    y: Some(field("psu.output", "supply.volts")),
                    ..Default::default()
                },
                Trace {
                    y: Some(field("psu.output", "amps")),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let card = |body| Card {
            metadata: Some(Metadata {
                label: "Supply".into(),
                ..Default::default()
            }),
            body: Some(body),
            ..Default::default()
        };
        let document = Document {
            sections: vec![Section {
                metadata: Some(Metadata {
                    label: "Power".into(),
                    ..Default::default()
                }),
                cards: vec![card(card::Body::Plot(plot)), card(card::Body::Markdown("Notes".into()))],
                sections: vec![Section {
                    cards: vec![card(card::Body::Evidence(EvidenceCard::Records as i32))],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let layout = layout(&document, &["dut.attempt".into()]);
        let visuals = &layout["pages"][0]["visuals"];
        assert_eq!(layout["pages"][0]["label"], "Power");
        assert_eq!(visuals[0]["kind"], "line");
        assert_eq!(visuals[0]["table"], "stream_psu_output");
        assert_eq!(visuals[0]["x"], "source_time");
        assert_eq!(visuals[0]["y"], serde_json::json!(["supply_volts", "amps"]));
        assert_eq!(visuals[1]["table"], "record_dut_attempt", "nested sections join their page; markdown has no visual");
        assert_eq!(visuals.as_array().unwrap().len(), 2);
        let results = &layout["pages"][1];
        assert_eq!(results["label"], "Results");
        let shown = results["visuals"].as_array().unwrap().iter().map(|visual| visual["table"].as_str().unwrap());
        assert_eq!(shown.collect::<Vec<_>>(), ["steps", "criteria", "checks"]);
    }
}
