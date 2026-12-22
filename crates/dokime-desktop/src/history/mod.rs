// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    components::{Cell, Column, CompactTable, Row, Width},
    library::context,
    route::Route,
    state::{Projection, Session},
};
use component::button::Button;
use component::scroll::ScrollableElement as _;
use dokime_client_internal as api;
use dokime_presentation::cycle;
use gpui_kit::*;

pub struct Comparison {
    session: Entity<Session>,
    details: Vec<(String, Entity<Projection<api::ExecutionDetail>>)>,
}
impl Comparison {
    pub fn new(session: Entity<Session>, ids: Vec<String>, cx: &mut Context<Self>) -> Self {
        let mut details = vec![];
        for id in ids {
            let name = id.clone();
            let data = Projection::load(
                &session,
                &[],
                move |host| {
                    let name = name.clone();
                    async move {
                        host.client()
                            .executions
                            .get_with(name, api::ExecutionsGetOptions { context: context(&host)?, at: None })
                            .await?
                            .execution
                            .ok_or_else(|| tonic::Status::not_found("Execution unavailable."))
                    }
                },
                cx,
            );
            cx.observe(&data, |_, _, cx| cx.notify()).detach();
            details.push((id, data))
        }
        Self { session, details }
    }
}
/// One column of the comparison: the run's facts by row label, or why they are missing.
fn facts(detail: &api::ExecutionDetail) -> Vec<(String, String)> {
    let mut rows = vec![
        ("Case".to_owned(), detail.admitted_template.as_ref().map_or_else(|| "Execution".into(), |m| m.label.clone())),
        ("Suite".to_owned(), detail.admitted_suite.as_ref().map_or_else(String::new, |m| m.label.clone())),
        ("Result".to_owned(), cycle::execution_status(detail).label().to_owned()),
    ];
    if let Some(summary) = &detail.summary {
        rows.push(("Attempt".into(), summary.ordinal.to_string()));
        rows.push(("Operator".into(), summary.operator.clone()));
        rows.push(("Machine".into(), summary.machine.clone()));
    }
    let reason = detail.outcome.as_ref().and_then(cycle::outcome).map_or("", |(_, reason)| reason);
    rows.push(("Reason".into(), reason.to_owned()));
    if let Some(dokime_sdk::origin::Kind::PluginRun(run)) = detail.origin.as_ref().and_then(|o| o.kind.as_ref())
        && let Some(case) = &run.test_case
    {
        rows.extend(
            cycle::parameter_rows(&case.parameters, &[])
                .into_iter()
                .map(|p| (dokime_presentation::format::unit(&p.label, &p.unit), p.value)),
        );
    }
    rows.push(("Steps".into(), detail.step_count.to_string()));
    rows.push(("Inputs".into(), detail.input_parameter_count.to_string()));
    rows.push(("Outputs".into(), detail.output_parameter_count.to_string()));
    rows
}

impl Render for Comparison {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // One column per run, one row per fact; values that differ between runs stand out.
        let runs: Vec<Result<Vec<(String, String)>, String>> = self
            .details
            .iter()
            .map(|(_, data)| {
                let read = data.read(cx);
                match (&read.value, &read.error) {
                    (Some(detail), _) => Ok(facts(detail)),
                    (None, Some(error)) => Err(crate::client::reason(error).to_owned()),
                    (None, None) => Err("Loading…".to_owned()),
                }
            })
            .collect();
        let mut labels: Vec<String> = vec![];
        for facts in runs.iter().flatten() {
            for (label, _) in facts {
                if !labels.contains(label) {
                    labels.push(label.clone());
                }
            }
        }
        let mut columns = vec![Column { label: "".into(), width: Width::Rems(9.) }];
        columns.extend((1..=runs.len()).map(|i| Column {
            label: format!("Run {i}").into(),
            width: Width::Rest,
        }));
        let mut rows: Vec<Row> = labels
            .iter()
            .map(|label| {
                let values: Vec<Option<&str>> = runs
                    .iter()
                    .map(|run| run.as_ref().ok().map(|f| f.iter().find(|(l, _)| l == label).map_or("", |(_, v)| v.as_str())))
                    .collect();
                let differs = values.iter().flatten().any(|v| Some(v) != values.iter().flatten().next());
                let mut cells = vec![Cell::Text(label.clone().into())];
                cells.extend(runs.iter().zip(&values).map(|(run, value)| match (run, value) {
                    (Ok(_), Some(v)) if differs => Cell::Marked(v.to_string().into()),
                    (Ok(_), Some(v)) => Cell::Text(v.to_string().into()),
                    (Err(why), _) => Cell::Text(why.clone().into()),
                    (Ok(_), None) => Cell::Text("".into()),
                }));
                Row { cells, open: None }
            })
            .collect();
        let mut open = vec![Cell::Text("".into())];
        for (i, (id, data)) in self.details.iter().enumerate() {
            let route = data.read(cx).value.as_ref().map(|detail| Route::execution(detail, id.clone()));
            open.push(match route {
                Some(route) => Cell::Element(
                    Button::new(("detail", i))
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(assets::IconName::ArrowRight)
                        .label("Open")
                        .on_click(cx.listener(move |this, _, _, cx| this.session.update(cx, |s, cx| s.navigate(route.clone(), cx))))
                        .into_any_element(),
                ),
                None => Cell::Text("".into()),
            });
        }
        rows.push(Row { cells: open, open: None });
        let table = CompactTable {
            id: "comparison".into(),
            selected: None,
            columns,
            rows,
        }
        .render(cx);
        div().id("compare-scroll").size_full().pr(crate::components::SCROLL_GUTTER).overflow_y_scrollbar().child(table)
    }
}
