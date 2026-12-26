// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use crate::components::{Cell, Column, CompactTable, Row, Width};
use crate::document::Document;
use crate::parameters::files::{Source as Input, download};
use data::{Lines, StepLine};
use dokime_presentation::format;
use dokime_sdk::FileValue;
use gpui_kit::component::{WindowExt as _, notification::Notification};

pub(super) struct Evidence {
    session: Entity<Session>,
    pub key: String,
    document: Entity<Document>,
    /// Notes belong to an execution, so a case without a selected one shows none.
    pub(super) notes: Option<Entity<notes::Notes>>,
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
        let scope = api::DocumentScope {
            cycle_id: cycle.clone(),
            execution_id: id.clone().unwrap_or_default(),
            case_id: if id.is_none() { case.clone() } else { String::new() },
        };
        let document = cx.new(|cx| Document::new(session.clone(), scope, window, cx));
        let notes = id.clone().map(|id| cx.new(|cx| notes::Notes::new(session.clone(), cycle.clone(), id, cx)));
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
            (_, Some(error)) => {
                components::notice_card(components::Notice::Failed(crate::client::reason(error).to_owned().into()), cx).into_any_element()
            }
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
                                let note = Notification::error(crate::client::reason(&e).to_owned());
                                let _ = window.update(cx, |_, window, cx| window.push_notification(note, cx));
                            }
                        })
                    })
                })
        });
        // The row's copy icon shows at its right end, beside the button.
        h_flex()
            .w_full()
            .pr_6()
            .gap_2()
            .child(div().flex_1().min_w_0().truncate().child(format::file(file)))
            .children(button)
            .into_any_element()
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
                    let value = match &p.file {
                        Some(file) => Cell::Named(Self::file(evidence, index, file, cx), p.value.to_string().into()),
                        None => Cell::Value(p.value.clone()),
                    };
                    Row {
                        cells: vec![Cell::Text(p.label.clone().into()), value],
                        open: None,
                    }
                })
                .collect(),
        }
    }

    fn steps(rows: &[StepLine], cx: &App) -> CompactTable {
        let column = |label: &str, width| Column { label: label.to_owned().into(), width };
        let limited = rows.iter().any(|step| !step.limits.is_empty());
        let judged = [column("Value", Width::Part(0.2)), column("Limits", Width::Part(0.2))];
        // A Message Takes the Row Below, Where It Has Room to Be Read in Full.
        let message = |step: &StepLine| {
            let text = SharedString::from(step.message.clone());
            let line = div().py_2().whitespace_normal().text_color(cx.theme().muted_foreground).child(text.clone());
            (!text.is_empty()).then(|| Row {
                cells: vec![Cell::Named(line.into_any_element(), text)],
                open: None,
            })
        };
        CompactTable {
            id: "steps".into(),
            selected: None,
            columns: [column("Step", Width::Rest), column("Status", Width::Rems(6.5))]
                .into_iter()
                .chain(judged.into_iter().filter(|_| limited))
                .chain([column("Time", Width::Rems(5.))])
                .collect(),
            rows: rows
                .iter()
                .flat_map(|step| {
                    let row = Row {
                        cells: [
                            Cell::Text(step.label.clone().into()),
                            Cell::Element(components::status_pill(step.status, cx).into_any_element()),
                        ]
                        .into_iter()
                        .chain([&step.value, &step.limits].into_iter().filter(|_| limited).map(|judged| Cell::Value(judged.clone())))
                        .chain([Cell::Value(step.duration.clone())])
                        .collect(),
                        open: None,
                    };
                    std::iter::once(row).chain(message(step))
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
            .children(self.notes.clone())
            .child(self.document.clone())
    }
}
