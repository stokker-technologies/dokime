// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

pub(crate) mod evidence;
use crate::{
    components::empty_state,
    library::context,
    route::Route,
    state::{Projection, Session},
};
use component::{ActiveTheme, button::Button, h_flex, v_flex};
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
impl Render for Comparison {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stacked = window.viewport_size().width <= px(850.) || self.details.len() > 2;
        let mut columns = if stacked { v_flex() } else { h_flex().items_start() }.id("comparison").gap_4();
        for (i, (id, data)) in self.details.iter().enumerate() {
            let read = data.read(cx);
            let Some(detail) = &read.value else {
                columns =
                    columns.child(empty_state(read.error.as_ref().map_or_else(|| "Loading…".to_owned(), |e| e.message().to_owned()), ""));
                continue;
            };
            let name = detail.admitted_template.as_ref().map_or_else(|| "Execution".into(), |m| m.label.clone());
            let suite = detail.admitted_suite.as_ref().map_or_else(String::new, |m| m.label.clone());
            let mut panel = if stacked { v_flex().w_full().flex_none() } else { v_flex().min_w_0().flex_1() }
                .gap_2()
                .child(div().text_xl().child(name))
                .child(
                    div().text_sm().text_color(cx.theme().muted_foreground).child(format!("{suite} · {}", cycle::execution_status(detail))),
                );
            if let Some(summary) = &detail.summary {
                panel = panel.child(format!("Attempt {} · {} · {}", summary.ordinal, summary.operator, summary.machine));
            }
            if let Some((_, reason)) = detail.outcome.as_ref().and_then(cycle::outcome)
                && !reason.is_empty()
            {
                panel = panel.child(reason.to_owned())
            }
            let route = Route::execution(detail, id.clone());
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
                .child(
                    Button::new(("detail", i))
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(assets::IconName::ArrowRight)
                        .label("Open Execution")
                        .on_click(cx.listener(move |this, _, _, cx| this.session.update(cx, |s, cx| s.navigate(route.clone(), cx)))),
                );
            columns = columns.child(panel);
        }
        div().id("compare-scroll").size_full().overflow_y_scroll().child(columns)
    }
}
