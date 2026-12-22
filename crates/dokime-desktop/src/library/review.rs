// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{context, new_cycle};
use crate::{
    components::{Cell, Column, CompactTable, Row, Width},
    connection::host,
    cycles::Picker,
    parameters,
    route::Route,
    state::Session,
};
use component::{ActiveTheme, Disableable, Sizable, WindowExt, button::Button, h_flex, input::Input, notification::Notification, v_flex};
use dokime_client_internal as api;
use dokime_presentation::{cycle, format};
use dokime_sdk::{FileSource, Parameter, origin, parameter_expression, value::Kind};
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
use tonic::Status;

pub(super) struct Review {
    pub selection: api::RegisteredSelection,
    /// The parameters some case sets away from its default: (label, unit symbol).
    columns: Vec<(String, String)>,
    /// One row per case, a value per column.
    cases: Vec<Vec<String>>,
    /// Whether any value differs from the template's defaults.
    changed: bool,
}

fn heading(title: &'static str, subtitle: String, cx: &App) -> Div {
    v_flex()
        .gap_0p5()
        .child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle))
}

impl Review {
    pub fn render(
        &self, picker: Entity<Picker>, creating: Option<Entity<new_cycle::Form>>, busy: bool,
        toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static, cx: &App,
    ) -> Div {
        let count = self.cases.len();
        let summary = match (count, self.changed) {
            (1, false) => "Adds 1 case with the default settings.".to_owned(),
            (1, true) => "Adds 1 case with your changes.".to_owned(),
            _ => format!("Adds {}, one per combination of swept values.", cycle::cases(count as u64)),
        };
        let mut cases = v_flex().gap_2().child(heading("Cases to Add", summary, cx));
        if !self.columns.is_empty() {
            let mut columns = vec![Column {
                label: "Case".into(),
                width: Width::Rems(4.),
            }];
            let part = 1. / self.columns.len() as f32;
            columns.extend(self.columns.iter().map(|(label, unit)| Column {
                label: if unit.is_empty() { label.clone().into() } else { format!("{label} {unit}").into() },
                width: if self.columns.len() == 1 { Width::Rest } else { Width::Part(part) },
            }));
            let rows = self
                .cases
                .iter()
                .enumerate()
                .map(|(i, values)| {
                    let mut cells = vec![Cell::Mono((i + 1).to_string().into())];
                    cells.extend(values.iter().map(|v| Cell::Mono(v.clone().into())));
                    Row { cells, open: None }
                })
                .collect();
            let table = CompactTable {
                id: "cases-to-add".into(),
                selected: None,
                columns,
                rows,
            };
            cases = cases.child(table.render(cx).test_support());
        }
        let creating_now = creating.is_some();
        let mut actions = h_flex().gap_2().ml_auto();
        if !creating_now {
            actions = actions.child(
                div()
                    .w(rems(14.))
                    .child(Input::new(picker.read(cx).search()).small().min_h(crate::settings_page::control_height(cx)).cleanable(true)),
            );
        }
        actions = actions.child(
            Button::new("new-cycle")
                .min_h(crate::settings_page::control_height(cx))
                .when(!creating_now, |b| b.icon(IconName::Plus))
                .when(creating_now, |b| b.icon(IconName::ArrowLeft))
                .label(if creating_now { "Open Cycles" } else { "New Cycle" })
                .disabled(busy)
                .on_click(toggle),
        );
        let (title, subtitle) = if creating_now {
            ("New Cycle", "The cases go into the new cycle.")
        } else {
            ("Cycle", "Choose an open cycle, or create a new one.")
        };
        let target = v_flex()
            .gap_2()
            .child(h_flex().gap_3().items_end().child(heading(title, subtitle.to_owned(), cx)).child(actions))
            .child(match creating {
                Some(form) => form.into_any_element(),
                None => picker.into_any_element(),
            });
        v_flex().gap_5().text_sm().child(cases).child(target)
    }
}

async fn cases(
    host: &host::Session, selection: api::RegisteredSelection, target: Option<String>,
) -> Result<api::CasesCreateResponse, Status> {
    let validate = target.is_none();
    let plan = api::SelectionPlan {
        cycle_id: target.unwrap_or_default(),
        selections: vec![selection],
        max_cases: 1000,
        ..Default::default()
    };
    let options = api::CasesCreateOptions {
        context: context(host)?,
        ..Default::default()
    };
    let result = host.client().cases.create_with(plan, validate, options).await?;
    if result.cases.is_empty() {
        return Err(Status::invalid_argument("No cases matched the selection."));
    }
    Ok(result)
}

pub(super) async fn preview(
    host: host::Session, selection: api::RegisteredSelection, parameters: Vec<Parameter>,
) -> Result<Review, Status> {
    let mut actual = vec![];
    for planned in cases(&host, selection.clone(), None).await?.cases {
        let Some(origin::Kind::PluginRun(run)) = planned.origin.and_then(|o| o.kind) else {
            return Err(Status::internal("Missing case origin."));
        };
        actual.push(run.test_case.ok_or_else(|| Status::internal("Missing case."))?.parameters);
    }
    // A parameter earns a column when some case sets it away from its default; one without a
    // literal default counts when the selection names it.
    let shown: Vec<&Parameter> = parameters
        .iter()
        .filter(|p| {
            let Some(name) = p.metadata.as_ref().map(|m| &m.identifier) else { return false };
            actual.iter().any(|values| {
                let Some(value) = values.get(name) else { return false };
                if let Some(Kind::File(file)) = &value.kind {
                    return file.source() == FileSource::Uploaded;
                }
                match p.expression.as_ref().and_then(|e| e.kind.as_ref()) {
                    Some(parameter_expression::Kind::Literal(default)) => default != value,
                    Some(_) => selection.parameters.iter().any(|entry| &entry.key == name),
                    None => true,
                }
            })
        })
        .collect();
    let cases = actual
        .iter()
        .map(|values| {
            shown
                .iter()
                .map(|p| {
                    let name = p.metadata.as_ref().map_or("", |m| &m.identifier);
                    values.get(name).map_or_else(String::new, |v| format::value(v, None))
                })
                .collect()
        })
        .collect();
    Ok(Review {
        selection,
        changed: !shown.is_empty(),
        columns: shown.iter().map(|p| (parameters::label(p), format::symbol(&p.unit).to_string())).collect(),
        cases,
    })
}

pub(super) async fn add(host: host::Session, id: String, selection: api::RegisteredSelection) -> Result<u64, Status> {
    let cases = cases(&host, selection, Some(id.clone())).await?.cases;
    let count = cases.len() as u64;
    let mut executions = vec![];
    for case in cases {
        executions.push(api::ExecutionBinding {
            case_id: case.case_id,
            execution_id: harmos::client::request_id()?,
        });
    }
    let options = api::ExecutionsCreateOptions {
        context: context(&host)?,
        ..Default::default()
    };
    host.client().executions.create_with(id, executions, crate::settings::operator(), options).await?;
    Ok(count)
}

pub(super) fn notify(session: Entity<Session>, cycle: String, name: String, count: u64, window: &mut Window, cx: &mut App) {
    let toast = Notification::success(format!("Added {} to {name}", cycle::cases(count)))
        .action(move |_, _, cx| {
            let session = session.clone();
            let cycle = cycle.clone();
            Button::new("open-cycle")
                .min_h(crate::settings_page::control_height(cx))
                .small()
                .icon(IconName::ArrowRight)
                .label("Open Cycle")
                .on_click(cx.listener(move |notice, _, w, cx| {
                    notice.dismiss(w, cx);
                    session.update(cx, |s, cx| {
                        s.navigate(
                            Route::Cycle {
                                cycle: cycle.clone(),
                                case: None,
                                execution: None,
                                focus: false,
                            },
                            cx,
                        )
                    });
                }))
        })
        .autohide(true);
    window.push_notification(toast, cx);
}
