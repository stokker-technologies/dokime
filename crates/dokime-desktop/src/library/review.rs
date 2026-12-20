// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{context, new_cycle};
use crate::{components::pill, connection::host, cycles::Picker, parameters, route::Route, state::Session};
use component::scroll::ScrollableElement as _;
use component::{Disableable, Sizable, WindowExt, button::Button, h_flex, notification::Notification, v_flex};
use dokime_client_internal as api;
use dokime_presentation::{cycle, format};
use dokime_sdk::{Parameter, origin, parameter_expression};
use gpui_kit::{assets::IconName, base::TestSupportExt, prelude::FluentBuilder, *};
use tonic::Status;

pub(super) struct Review {
    pub selection: api::RegisteredSelection,
    lines: Vec<Vec<String>>,
}

impl Review {
    pub fn render(&self, picker: Entity<Picker>, session: Entity<Session>, busy: bool, cx: &App) -> Div {
        let cases = v_flex().id("review").max_h(rems(10.)).gap_1().overflow_y_scrollbar().children(self.lines.iter().enumerate().map(
            |(i, changes)| {
                let summary = if changes.is_empty() { "Defaults".into() } else { changes.join(", ") };
                h_flex()
                    .id(("preview", i))
                    .aria_label(format!("Case {} {summary}", i + 1))
                    .gap_2()
                    .flex_shrink_0()
                    .child(format!("Case {}", i + 1))
                    .when(changes.is_empty(), |row| row.child("Defaults"))
                    .children(changes.iter().cloned().map(pill))
                    .test_support()
            },
        ));
        let target = picker.clone();
        v_flex()
            .gap_3()
            .text_sm()
            .child(cycle::cases(self.lines.len() as u64))
            .child(cases)
            .child(
                h_flex().justify_between().child("Open Cycles").child(
                    Button::new("new-cycle")
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(IconName::Plus)
                        .label("New Cycle")
                        .disabled(busy)
                        .on_click(move |_, w, cx| new_cycle::open(session.clone(), Some(target.clone()), w, cx)),
                ),
            )
            .child(picker)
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
    let mut lines = vec![];
    for planned in cases(&host, selection.clone(), None).await?.cases {
        let Some(origin::Kind::PluginRun(run)) = planned.origin.and_then(|o| o.kind) else {
            return Err(Status::internal("Missing case origin."));
        };
        let case = run.test_case.ok_or_else(|| Status::internal("Missing case."))?;
        let changes = parameters
            .iter()
            .filter_map(|p| {
                let name = &p.metadata.as_ref()?.identifier;
                let actual = case.parameters.get(name)?;
                match p.expression.as_ref().and_then(|e| e.kind.as_ref()) {
                    Some(parameter_expression::Kind::Literal(default)) if default == actual => return None,
                    Some(parameter_expression::Kind::Literal(_)) => {}
                    Some(_) if !selection.parameters.iter().any(|entry| &entry.key == name) => return None,
                    _ => {}
                }
                Some(format!("{} {} {}", parameters::label(p), format::value(actual, None), format::symbol(&p.unit)).trim_end().to_owned())
            })
            .collect();
        lines.push(changes);
    }
    Ok(Review { selection, lines })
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
    host.client().executions.create_with(id, executions, options).await?;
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
