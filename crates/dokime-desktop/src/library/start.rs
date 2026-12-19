// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Template, context};
use crate::{
    client,
    parameters::Editor,
    route::Route,
    state::{Change, Projection, Session},
};
use component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_sdk::Metadata;
use gpui_kit::*;
use std::rc::Rc;
use tonic::Status;

pub(crate) fn new_cycle(session: Entity<Session>, window: &mut Window, cx: &mut App) {
    open(session, None, window, cx)
}

pub(super) fn open(session: Entity<Session>, template: Option<Rc<Template>>, window: &mut Window, cx: &mut App) {
    let title = template.as_ref().map_or_else(|| "New Cycle".into(), |t| t.name());
    let form = cx.new(|cx: &mut Context<Form>| {
        let active = Projection::load(
            &session,
            &[Change::Runtime],
            |host| async move {
                host.client()
                    .cycles
                    .list_with(
                        api::CycleSelection {
                            sealed: Some(false),
                            ..Default::default()
                        },
                        Default::default(),
                        Default::default(),
                        api::CyclesListOptions {
                            context: context(&host)?,
                            ..Default::default()
                        },
                    )
                    .await
            },
            cx,
        );
        cx.observe(&active, |_, _, cx| cx.notify()).detach();
        let label = cx.new(|cx| InputState::new(window, cx).placeholder("Cycle Name"));
        let editor = Editor::new(template.as_ref().map_or(&[], |t| t.template.parameters.as_slice()), window, cx);
        Form {
            session,
            template,
            label,
            editor,
            active,
            error: None,
            busy: false,
        }
    });
    window.open_dialog(cx, move |dialog, _, _| dialog.centered().title(title.clone()).child(form.clone()));
}
struct Form {
    session: Entity<Session>,
    template: Option<Rc<Template>>,
    label: Entity<InputState>,
    editor: Editor,
    active: Entity<Projection<api::CyclesListResponse>>,
    error: Option<String>,
    busy: bool,
}
impl Form {
    fn submit(&mut self, target: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let label = self.label.read(cx).value().trim().to_owned();
        let prepare = || -> Result<_, String> {
            if target.is_none() && label.is_empty() {
                return Err("Enter a cycle name.".into());
            }
            let mut selections = vec![];
            if let Some(t) = &self.template {
                selections.push(api::RegisteredSelection {
                    suite_id: t.suite.identifier.clone(),
                    template_id: t.template.metadata.as_ref().ok_or("Missing template.")?.identifier.clone(),
                    parameters: self.editor.values(cx)?,
                    files: vec![],
                });
            }
            Ok((self.session.read(cx).client.clone().ok_or("Connect to a backend.")?, selections))
        };
        let (host, selections) = match prepare() {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(e);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let handle = window.window_handle();
        client::unary(cx, submit(host, label, target, selections), move |this, result, cx| {
            this.busy = false;
            match result {
                Ok(cycle) => {
                    let _ = handle.update(cx, |_, window, cx| window.close_dialog(cx));
                    this.session.update(cx, |s, cx| {
                        s.invalidate(Change::Runtime, cx);
                        s.navigate(
                            Route::Cycle {
                                cycle,
                                case: None,
                                execution: None,
                                focus: false,
                            },
                            cx,
                        )
                    });
                }
                Err(e) => this.error = Some(e.message().into()),
            }
            cx.notify()
        })
        .detach()
    }
}
impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = v_flex().gap_3();
        if let Some(t) = &self.template {
            if let Some(meta) = &t.template.metadata {
                body = body.child(meta.description.clone())
            }
            if !t.template.parameters.is_empty() {
                body = body
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Separate values with commas or use 1..5, arange(1,5) or linspace(1,5,3)."),
                    )
                    .child(self.editor.render(cx))
            }
        }
        body = body.child(Input::new(&self.label)).child(
            Button::new("create")
                .primary()
                .disabled(self.busy)
                .label(if self.template.is_some() { "Start New Cycle" } else { "Create Cycle" })
                .on_click(cx.listener(|this, _, w, cx| this.submit(None, w, cx))),
        );
        if self.template.is_some()
            && let Some(page) = &self.active.read(cx).value
        {
            for cycle in &page.cycles {
                let id = cycle.cycle_id.clone();
                let name = cycle.metadata.as_ref().map_or("Untitled", |m| &m.label);
                body = body.child(
                    Button::new(SharedString::from(id.clone()))
                        .label(format!("Append to {name}"))
                        .disabled(self.busy)
                        .on_click(cx.listener(move |this, _, w, cx| this.submit(Some(id.clone()), w, cx))),
                );
            }
        }
        div()
            .id("cycle-form")
            .max_h(rems(30.))
            .overflow_y_scroll()
            .child(body.children(self.error.clone().map(|e| div().text_color(cx.theme().danger).child(e))))
    }
}

async fn submit(
    host: crate::connection::host::Session, label: String, target: Option<String>, selections: Vec<api::RegisteredSelection>,
) -> Result<String, Status> {
    let client = host.client();
    let mut cases = vec![];
    if !selections.is_empty() {
        let plan = api::SelectionPlan {
            cycle_id: target.clone().unwrap_or_default(),
            selections,
            max_cases: 1000,
            ..Default::default()
        };
        cases = client
            .cases
            .create_with(
                plan,
                target.is_none(),
                api::CasesCreateOptions {
                    context: context(&host)?,
                    ..Default::default()
                },
            )
            .await?
            .cases;
        if cases.is_empty() {
            return Err(Status::invalid_argument("No cases matched the selection."));
        }
    }
    if let Some(id) = target {
        let mut executions = vec![];
        for case in cases {
            executions.push(api::ExecutionBinding {
                case_id: case.case_id,
                execution_id: harmos::client::request_id()?,
            })
        }
        client
            .executions
            .create_with(
                id.clone(),
                executions,
                api::ExecutionsCreateOptions {
                    context: context(&host)?,
                    ..Default::default()
                },
            )
            .await?;
        return Ok(id);
    }
    let origins =
        cases.into_iter().map(|c| c.origin.ok_or_else(|| Status::internal("Missing case origin."))).collect::<Result<Vec<_>, _>>()?;
    let metadata = Metadata { label, ..Default::default() };
    let created = client
        .cycles
        .create_with(
            origins,
            metadata,
            true,
            "",
            api::CyclesCreateOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    created.cycle.map(|c| c.cycle_id).ok_or_else(|| Status::internal("Missing cycle."))
}
