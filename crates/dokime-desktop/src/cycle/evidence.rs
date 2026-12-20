// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use crate::components::{Cell, Column, CompactTable, Row, Width};
use crate::document::{Document, DocumentSection, Section, Source};
use crate::parameters::files::{Source as Input, download};
use data::{Lines, StepLine};
use dokime_presentation::format;
use dokime_sdk::FileValue;
use gpui_kit::component::{WindowExt as _, notification::Notification};

pub(super) struct Evidence {
    session: Entity<Session>,
    pub key: String,
    document: Vec<Entity<DocumentSection>>,
    pub(super) notes: Entity<notes::Notes>,
    parameters: Entity<Projection<Lines>>,
    steps: Option<Entity<Projection<Vec<StepLine>>>>,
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
        cx.observe(&parameters, |_, _, cx| cx.notify()).detach();
        if let Some(steps) = &steps {
            cx.observe(steps, |_, _, cx| cx.notify()).detach();
        }
        Self {
            session: session.clone(),
            key,
            document,
            notes,
            parameters,
            steps,
        }
    }

    fn section<T: 'static>(
        title: &'static str, description: &'static str, projection: &Entity<Projection<Vec<T>>>,
        table: impl FnOnce(&[T], &App) -> CompactTable, cx: &App,
    ) -> Div {
        let state = projection.read(cx);
        let body = match (&state.value, &state.error) {
            (Some(rows), _) if !rows.is_empty() => table(rows, cx).render(cx).into_any_element(),
            (_, Some(error)) => components::notice_card(components::Notice::Failed(message(error).into()), cx).into_any_element(),
            (None, None) => components::notice_card(components::Notice::Loading, cx).into_any_element(),
            (Some(_), None) => components::notice_card(components::Notice::Empty(format!("No {title}").into()), cx).into_any_element(),
        };
        components::Section {
            title: title.into(),
            subtitle: description.into(),
            actions: vec![],
            body,
        }
        .render(cx)
    }

    /// A file input's value: the file it ran with, and a way to save a copy of it.
    fn file(evidence: &Entity<Self>, index: usize, file: &FileValue, cx: &App) -> AnyElement {
        let button = file.file.clone().map(|stored| {
            let (evidence, name) = (evidence.clone(), file.name.clone());
            Button::new(("download-input", index))
                .min_h(crate::settings_page::control_height(cx))
                .small()
                .ghost()
                .icon(IconName::Download)
                .label("Download")
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    let window = window.window_handle();
                    evidence.update(cx, |this, cx| {
                        let Some(host) = this.session.read(cx).client.clone() else { return };
                        download(host, Input::Stored(stored.clone()), &name, cx, move |_, result, cx| {
                            if let Err(e) = result {
                                let note = Notification::error(e.message().to_owned());
                                let _ = window.update(cx, |_, window, cx| window.push_notification(note, cx));
                            }
                        })
                    })
                })
        });
        h_flex().w_full().gap_2().child(div().flex_1().min_w_0().truncate().child(format::file(file))).children(button).into_any_element()
    }

    fn parameters(evidence: &Entity<Self>, rows: &[model::ParameterRow], cx: &App) -> CompactTable {
        CompactTable {
            id: "parameters".into(),
            selected: None,
            columns: vec![
                Column {
                    label: "Parameter".into(),
                    width: Width::Part(0.4),
                },
                Column {
                    label: "Value".into(),
                    width: Width::Rest,
                },
            ],
            rows: rows
                .iter()
                .enumerate()
                .map(|(index, p)| {
                    let (title, mut pairs) =
                        (SharedString::from(p.label.clone()), vec![("Value".into(), SharedString::from(p.value.clone()))]);
                    pairs.extend(p.details.iter().map(|(k, v)| (SharedString::from(k.clone()), SharedString::from(v.clone()))));
                    let open: crate::components::Open = std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                        let (title, pairs) = (title.clone(), pairs.clone());
                        window.open_dialog(cx, move |dialog, w, cx| {
                            dialog
                                .centered()
                                .width(crate::components::detail_width(w))
                                .title(title.clone())
                                .child(crate::components::fields("parameter-details", &pairs, cx))
                        });
                    });
                    let value = match &p.file {
                        Some(file) => Cell::Element(Self::file(evidence, index, file, cx)),
                        None => Cell::Text(p.value.clone().into()),
                    };
                    Row {
                        cells: vec![Cell::Unit(p.label.clone().into(), p.unit.clone().into()), value],
                        open: Some(open),
                    }
                })
                .collect(),
        }
    }

    fn steps(rows: &[StepLine], cx: &App) -> CompactTable {
        CompactTable {
            id: "steps".into(),
            selected: None,
            columns: vec![
                Column { label: "Step".into(), width: Width::Rest },
                Column {
                    label: "Status".into(),
                    width: Width::Rems(8.),
                },
                Column {
                    label: "Time".into(),
                    width: Width::Rems(6.),
                },
                Column {
                    label: "Message".into(),
                    width: Width::Part(0.36),
                },
            ],
            rows: rows
                .iter()
                .map(|step| Row {
                    cells: vec![
                        Cell::Text(step.label.clone().into()),
                        Cell::Element(components::status_pill(step.status, cx).into_any_element()),
                        Cell::Mono(step.duration.clone().into()),
                        Cell::Text(step.message.clone().into()),
                    ],
                    open: None,
                })
                .collect(),
        }
    }
}

impl Render for Evidence {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let evidence = cx.entity();
        let parameters = |rows: &[model::ParameterRow], cx: &App| Self::parameters(&evidence, rows, cx);
        v_flex()
            .gap_6()
            .child(Self::section("Parameters", "Inputs and outputs for this case.", &self.parameters, parameters, cx))
            .children(
                self.steps
                    .as_ref()
                    .map(|p| Self::section("Steps & Criteria", "Execution order, status and elapsed time.", p, Self::steps, cx)),
            )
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
