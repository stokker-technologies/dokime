// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use data::Lines;

pub(super) struct Evidence {
    pub key: String,
    notes: Entity<notes::Notes>,
    parameters: Entity<Projection<Lines>>,
    steps: Option<Entity<Projection<Lines>>>,
}

impl Evidence {
    pub fn new(session: &Entity<Session>, cycle: String, key: String, case: String, id: Option<String>, cx: &mut Context<Self>) -> Self {
        let notes = cx.new(|cx| notes::Notes::new(session.clone(), cycle.clone(), case.clone(), id.clone(), cx));
        let steps = id.clone().map(|id| Projection::load(session, &[Change::Runtime], move |h| data::steps(h, id.clone()), cx));
        let parameters =
            Projection::load(session, &[Change::Runtime], move |h| data::parameters(h, cycle.clone(), case.clone(), id.clone()), cx);
        for p in [Some(&parameters), steps.as_ref()].into_iter().flatten() {
            cx.observe(p, |_, _, cx| cx.notify()).detach();
        }
        Self { key, notes, parameters, steps }
    }

    fn artifacts_report_records_and_traceability(&self) -> Option<AnyView> {
        None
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
            .children(self.artifacts_report_records_and_traceability())
    }
}
