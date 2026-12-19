// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use crate::document::{Document, DocumentSection, Section, Source};
use data::Lines;

pub(super) struct Evidence {
    pub key: String,
    document: Vec<Entity<DocumentSection>>,
    notes: Entity<notes::Notes>,
    parameters: Entity<Projection<Lines>>,
    steps: Option<Entity<Projection<Lines>>>,
}

impl Evidence {
    pub fn new(
        session: &Entity<Session>, cycle: String, case: api::CaseSummary, id: Option<String>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let suite = case.suite_id;
        let template = case.template_id;
        let case = case.case_id;
        let key = id.clone().unwrap_or_else(|| case.clone());
        let document = id.clone().map(|execution| cx.new(|cx| Document::new(session.clone(), Source { execution }, window, cx)));
        let document = document
            .map(|doc| {
                [Section::Artifacts, Section::Report, Section::Records, Section::Traceability]
                    .into_iter()
                    .map(|s| Document::section(&doc, s, cx))
                    .collect()
            })
            .unwrap_or_default();
        let notes = cx.new(|cx| notes::Notes::new(session.clone(), cycle.clone(), case.clone(), id.clone(), cx));
        let steps = id.clone().map(|id| Projection::load(session, &[Change::Runtime], move |h| data::steps(h, id.clone()), cx));
        let definitions = std::sync::Arc::new(tokio::sync::OnceCell::new());
        let parameters = Projection::load(
            session,
            &[Change::Runtime],
            move |h| {
                let (suite, template, definitions) = (suite.clone(), template.clone(), definitions.clone());
                let (cycle, case, id) = (cycle.clone(), case.clone(), id.clone());
                async move {
                    let defs = definitions
                        .get_or_init(|| async {
                            let options = api::SuitesGetOptions {
                                context: data::options(&h).ok()?,
                                ..Default::default()
                            };
                            let suite = h.client().suites.get_with(suite, options).await.ok()?.value?;
                            suite
                                .templates
                                .into_iter()
                                .find(|t| t.metadata.as_ref().is_some_and(|m| m.identifier == template))
                                .map(|t| t.parameters)
                        })
                        .await;
                    data::parameters(h, cycle, case, id, defs.as_deref().unwrap_or_default()).await
                }
            },
            cx,
        );
        for p in [Some(&parameters), steps.as_ref()].into_iter().flatten() {
            cx.observe(p, |_, _, cx| cx.notify()).detach();
        }
        Self { key, document, notes, parameters, steps }
    }

    fn section(title: &'static str, description: &'static str, projection: &Entity<Projection<Lines>>, cx: &App) -> Div {
        let state = projection.read(cx);
        let count = state.value.as_ref().map_or(0, Vec::len);
        let rows = projection.clone();
        let mut body = v_flex().gap_2();
        if let Some(e) = &state.error {
            body = body.child(div().text_color(cx.theme().danger).child(message(e)))
        }
        if count > 0 {
            body = body.child(
                uniform_list((title, projection.entity_id()), count, move |range, _, cx| {
                    let lines = rows.read(cx).value.as_deref().unwrap_or_default();
                    range
                        .filter_map(|i| lines.get(i))
                        .map(|(name, value)| {
                            h_flex()
                                .w_full()
                                .gap_3()
                                .h_8()
                                .child(div().w_1_3().truncate().text_color(cx.theme().muted_foreground).child(name.clone()))
                                .child(div().flex_1().min_w_0().truncate().child(value.clone()))
                        })
                        .collect::<Vec<_>>()
                })
                .h(rems(count.min(10) as f32 * 2.))
                .w_full(),
            );
        } else if state.error.is_none() {
            body = body.child(if state.value.is_none() { "Loading…".to_owned() } else { format!("No {title}") });
        }
        components::Section {
            title: title.into(),
            subtitle: description.into(),
            actions: vec![],
            body: components::card(body, cx).into_any_element(),
        }
        .render(cx)
    }
}

impl Render for Evidence {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_6()
            .child(Self::section("Parameters", "Inputs and outputs for this case.", &self.parameters, cx))
            .children(self.steps.as_ref().map(|p| Self::section("Steps & Criteria", "Execution order, status and elapsed time.", p, cx)))
            .child(self.notes.clone())
            .when(!self.document.is_empty(), |v| {
                v.child(
                    v_flex()
                        .gap_6()
                        .id("inline-report")
                        .aria_label("Report")
                        .w_full()
                        .flex_none()
                        .children(self.document.clone())
                        .test_support(),
                )
            })
    }
}
