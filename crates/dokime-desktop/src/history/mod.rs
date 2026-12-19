// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod evidence;
mod report;

use crate::{
    components::empty_state,
    cycles::Cycles,
    document::{Document, Source},
    library::context,
    route::Route,
    state::{Projection, Session},
};
use component::{ActiveTheme, Sizable, button::Button, h_flex, v_flex};
use dokime_client_internal as api;
use dokime_presentation::cycle;
use gpui_kit::*;

pub struct History {
    session: Entity<Session>,
    browser: Option<Entity<Cycles>>,
    details: Vec<(String, Entity<Projection<api::ExecutionDetail>>)>,
    document: Option<Entity<Document>>,
    evidence: Option<Entity<component::table::TableState<evidence::Evidence>>>,
    message: Option<String>,
    saving: bool,
}
impl History {
    pub fn new(session: Entity<Session>, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let browser = (route == Route::History).then(|| cx.new(|cx| Cycles::new(session.clone(), Route::History, window, cx)));
        let document = if let Route::Detail { execution } = &route {
            Some(cx.new(|cx| Document::new(session.clone(), Source { execution: execution.clone() }, window, cx)))
        } else {
            None
        };
        let ids = match route {
            Route::Comparison { executions } => executions,
            Route::Detail { execution } => vec![execution],
            _ => vec![],
        };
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
            cx.observe(&data, |this, _, cx| {
                this.evidence = None;
                cx.notify()
            })
            .detach();
            details.push((id, data))
        }
        Self {
            session,
            browser,
            document,
            details,
            evidence: None,
            message: None,
            saving: false,
        }
    }
}
impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(browser) = &self.browser {
            return browser.clone().into_any_element();
        }
        let mut columns = h_flex().id("comparison").items_start().gap_4().overflow_x_scroll();
        for (i, (id, data)) in self.details.iter().enumerate() {
            let read = data.read(cx);
            let Some(detail) = &read.value else {
                columns =
                    columns.child(empty_state(read.error.as_ref().map_or_else(|| "Loading…".to_owned(), |e| e.message().to_owned()), ""));
                continue;
            };
            let name = detail.admitted_template.as_ref().map_or_else(|| "Execution".into(), |m| m.label.clone());
            let suite = detail.admitted_suite.as_ref().map_or_else(String::new, |m| m.label.clone());
            let mut panel = v_flex().min_w_64().flex_1().gap_2().child(div().text_xl().child(name)).child(
                div().text_sm().text_color(cx.theme().muted_foreground).child(format!("{suite} · {}", cycle::execution_label(detail))),
            );
            if let Some(summary) = &detail.summary {
                panel = panel.child(format!("Attempt {} · {} · {}", summary.ordinal, summary.operator, summary.machine));
            }
            if let Some((_, reason)) = detail.outcome.as_ref().and_then(cycle::outcome)
                && !reason.is_empty()
            {
                panel = panel.child(reason.to_owned())
            }
            let execution = id.clone();
            if self.document.is_none() {
                if let Some(dokime_sdk::origin::Kind::PluginRun(run)) = detail.origin.as_ref().and_then(|o| o.kind.as_ref())
                    && let Some(case) = &run.test_case
                {
                    for (label, value) in cycle::parameter_rows(&case.parameters, &[]) {
                        panel = panel.child(crate::components::form_row(label, div().child(value)));
                    }
                }
                panel = panel
                    .child(format!(
                        "{} Steps · {} Inputs · {} Outputs",
                        detail.step_count, detail.input_parameter_count, detail.output_parameter_count
                    ))
                    .child(Button::new(("detail", i)).label("Open Execution").on_click(cx.listener(move |this, _, _, cx| {
                        this.session.update(cx, |s, cx| s.navigate(Route::Detail { execution: execution.clone() }, cx))
                    })));
            } else if !detail.seal.is_empty()
                && let Some(position) = detail.resolved_at.clone()
            {
                let mut actions = h_flex().gap_2().flex_wrap().child(Button::new("document").small().label("Document").on_click(
                    cx.listener(|this, _, _, cx| {
                        this.evidence = None;
                        cx.notify()
                    }),
                ));
                let mut sources =
                    vec![("Records".to_owned(), evidence::Kind::Records(Default::default())), ("Files".to_owned(), evidence::Kind::Files)];
                if let Some(schemas) = &detail.schemas {
                    for stream in &schemas.streams {
                        let title = stream.metadata.as_ref().map_or_else(|| "Telemetry".into(), |m| m.label.clone());
                        sources.push((title, evidence::Kind::Samples(Box::new(stream.clone()))));
                    }
                }
                for (index, (name, kind)) in sources.into_iter().enumerate() {
                    let id = id.clone();
                    let position = position.clone();
                    actions = actions.child(Button::new(("evidence", index)).small().label(name).on_click(cx.listener(
                        move |this, _, window, cx| {
                            let table = evidence::open(&this.session, id.clone(), position.clone(), kind.clone(), window, cx);
                            cx.observe(&table, |_, _, cx| cx.notify()).detach();
                            this.evidence = Some(table);
                            cx.notify()
                        },
                    )));
                }
                actions = actions.child(
                    Button::new("report")
                        .small()
                        .label(if self.saving { "Saving…" } else { "Save Report" })
                        .on_click(cx.listener(move |this, _, _, cx| this.save(execution.clone(), cx))),
                );
                panel = panel.child(actions).children(self.message.clone());
            }
            columns = columns.child(panel);
        }
        if self.document.is_none() {
            return div().id("compare-scroll").size_full().overflow_y_scroll().child(columns).into_any_element();
        }
        let mut body = v_flex().size_full().gap_3().child(columns);
        if let Some(table) = &self.evidence {
            let d = table.read(cx).delegate();
            body = body.children(d.message.clone()).child(div().flex_1().min_h_0().child(crate::components::table_panel(table)));
        } else if let Some(document) = &self.document {
            body = body.child(div().flex_1().min_h_0().child(document.clone()))
        }
        body.into_any_element()
    }
}
