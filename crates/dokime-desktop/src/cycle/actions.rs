// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use component::{
    WindowExt,
    checkbox::Checkbox,
    input::{Input, InputState},
    menu::{DropdownMenu, PopupMenuItem},
};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
enum Action {
    Settings(String, bool),
    Start(String),
    Archive(bool),
    Delete(Vec<String>),
    New(String),
    Seal,
    Rerun(String, bool),
    Follow,
    Library,
    Report,
    Move(String, bool),
    Focus,
}

impl Cycle {
    pub(super) fn menu(&self, plan: &Plan, node: Option<&Node>, cx: &Context<Self>) -> impl IntoElement {
        let mut actions = vec![];
        let id = node.and_then(Node::id).map(str::to_owned);
        let name = id.as_ref().and_then(|key| self.labels.get(key)).cloned().unwrap_or_else(|| {
            node.map_or_else(|| plan.cycle.metadata.as_ref().map(|m| m.label.clone()).unwrap_or_default(), |n| n.title.clone())
        });
        if let Some(n) = node {
            actions.push(("Move Up", Action::Move(n.key().into(), false)));
            actions.push(("Move Down", Action::Move(n.key().into(), true)));
            if !plan.cycle.sealed
                && n.newest
                && n.execution.as_ref().is_none_or(|e| e.summary.as_ref().is_some_and(|s| s.state() != api::ExecutionState::Open))
            {
                actions.push(("New Execution", Action::New(n.case.case_id.clone())));
            }
            if let Some(summary) = n.execution.as_ref().and_then(|e| e.summary.as_ref()) {
                if n.execution.as_ref().and_then(|e| e.controls.as_ref()).or(summary.controls.as_ref()).is_some_and(|c| c.can_start)
                    && !self.busy.contains(&summary.execution_id)
                    && !self.session.read(cx).stale
                {
                    actions.push(("Start", Action::Start(summary.execution_id.clone())));
                }
                actions.push(("Execution Settings", Action::Settings(name.clone(), plan.cycle.continue_automatically)));
                if summary.state() != api::ExecutionState::Open {
                    actions.push(("Download Report", Action::Report));
                    actions.push((if summary.archived { "Unarchive" } else { "Archive" }, Action::Archive(!summary.archived)));
                }
            }
            let cases: Vec<_> =
                if self.marked.contains(n.key()) { plan.rows.iter().filter(|r| self.marked.contains(r.key())).collect() } else { vec![n] };
            if !plan.cycle.sealed && cases.iter().all(|r| r.newest && r.case.actions.as_ref().is_some_and(|a| a.delete)) {
                actions.push((
                    if cases.len() == 1 { "Delete Case" } else { "Delete Selected Cases" },
                    Action::Delete(cases.iter().map(|r| r.case.case_id.clone()).collect()),
                ));
            }
        } else {
            actions.push(("Cycle Settings", Action::Settings(name.clone(), plan.cycle.continue_automatically)));
            actions.push((if self.follow { "Stop Following" } else { "Follow Active Execution" }, Action::Follow));
            if plan.cycle.running_count == 0 && plan.cycle.queued_count == 0 {
                actions.push(("Rerun Cycle", Action::Rerun(name, plan.cycle.continue_automatically)));
            }
            if plan.cycle.sealed {
                actions.push(("Download Report", Action::Report));
                actions.push((if plan.cycle.archived { "Unarchive" } else { "Archive" }, Action::Archive(!plan.cycle.archived)));
            } else {
                actions.push(("Add Cases", Action::Library));
                actions.push(("Seal Cycle", Action::Seal));
            }
            actions.push((if self.focus { "Exit Focus Mode" } else { "Focus Mode" }, Action::Focus));
        }
        let owner = cx.weak_entity();

        let key = node.map(Node::key).map(str::to_owned);
        Button::new(SharedString::from(format!("menu-{}", key.as_deref().unwrap_or("cycle"))))
            .small()
            .ghost()
            .label("…")
            .tooltip(if node.is_some() { "Case Actions" } else { "Cycle Actions" })
            .dropdown_menu(move |mut menu, _, _| {
                for (label, action) in &actions {
                    let label = *label;
                    let (owner, action, id) = (owner.clone(), action.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |this, cx| this.perform(action.clone(), label, id.clone(), w, cx));
                    }));
                }
                menu
            })
    }

    fn perform(&mut self, action: Action, label: &'static str, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let cycle = self.id.clone();
        match action {
            Action::Move(key, down) => self.reorder(&key, down, cx),
            Action::Follow => {
                self.follow = !self.follow;
                self.sync(w, cx)
            }
            Action::Report => self.download(id, cx),
            Action::Focus => self.navigate(
                Route::Cycle {
                    cycle,
                    case: None,
                    execution: self.selected.clone(),
                    focus: !self.focus,
                },
                cx,
            ),
            Action::Library => self.navigate(Route::Library, cx),
            Action::Settings(name, automatic) => self.settings(id, name, automatic, w, cx),
            Action::Archive(archive) => self.edit(id, None, None, Some(archive), cx),
            Action::Rerun(name, automatic) => self.rerun(name, automatic, cx),
            Action::Start(name) => self.command(name.clone(), move |h| data::control(h, name, "Start"), cx),
            Action::New(case_id) => self.command(
                case_id.clone(),
                move |h| async move {
                    let execution_id = harmos::client::request_id()?;
                    let binding = api::ExecutionBinding {
                        case_id,
                        execution_id: execution_id.clone(),
                    };
                    let options = api::ExecutionsCreateOptions {
                        context: data::options(&h)?,
                        ..Default::default()
                    };
                    h.client().executions.create_with(cycle, vec![binding], options).await?;
                    Ok(Some(execution_id))
                },
                cx,
            ),
            Action::Delete(_) | Action::Seal => {
                let owner = cx.weak_entity();
                let description = if matches!(action, Action::Seal) {
                    "Sealing ends the cycle and saves its evidence."
                } else {
                    "The selected cases will be removed from this cycle."
                };
                components::Confirm {
                    title: format!("{label}?").into(),
                    description: description.into(),
                    action: label.into(),
                    destructive: true,
                }
                .open(w, cx, move |_, cx| {
                    let action = action.clone();
                    let cycle = cycle.clone();
                    let _ = owner.update(cx, |this, cx| {
                        this.command(
                            label.into(),
                            move |h| async move {
                                if let Action::Delete(cases) = action {
                                    let mut tasks = tokio::task::JoinSet::new();
                                    for case in cases {
                                        let (h, cycle) = (h.clone(), cycle.clone());
                                        let options = api::CasesDeleteOptions {
                                            context: data::options(&h)?,
                                            ..Default::default()
                                        };
                                        tasks.spawn(async move { h.client().cases.delete_with(case, cycle, options).await });
                                    }
                                    while let Some(result) = tasks.join_next().await {
                                        result.map_err(|e| Status::internal(e.to_string()))??;
                                    }
                                } else {
                                    let options = api::CyclesSealOptions {
                                        context: data::options(&h)?,
                                        ..Default::default()
                                    };
                                    h.client().cycles.seal_with(cycle, options).await?;
                                }
                                Ok(None)
                            },
                            cx,
                        )
                    });
                })
            }
        }
    }

    fn rerun(&mut self, name: String, automatic: bool, cx: &mut Context<Self>) {
        let Some(h) = self.session.read(cx).client.clone() else { return };
        if !self.busy.insert("rerun".into()) {
            return;
        }
        let cycle = self.id.clone();
        client::unary(
            cx,
            async move {
                let meta = dokime_sdk::Metadata {
                    label: format!("{name} Rerun"),
                    ..Default::default()
                };
                let options = api::CyclesCreateOptions {
                    context: data::options(&h)?,
                    ..Default::default()
                };
                h.client()
                    .cycles
                    .create_with(vec![], meta, automatic, cycle, options)
                    .await?
                    .cycle
                    .ok_or_else(|| Status::not_found("Cycle unavailable"))
            },
            |this, result, cx| {
                this.busy.remove("rerun");
                match result {
                    Ok(c) => this.navigate(
                        Route::Cycle {
                            cycle: c.cycle_id,
                            case: None,
                            execution: None,
                            focus: false,
                        },
                        cx,
                    ),
                    Err(e) => this.error = Some(message(&e)),
                }
                cx.notify()
            },
        )
        .detach()
    }
    fn navigate(&self, route: Route, cx: &mut Context<Self>) {
        self.session.update(cx, |s, cx| s.navigate(route, cx));
    }

    fn settings(&self, id: Option<String>, name: String, automatic: bool, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(w, cx).default_value(name));
        let auto = Rc::new(Cell::new(automatic));
        let owner = cx.weak_entity();
        w.open_dialog(cx, move |dialog, _, _| {
            let (owner, id, input, auto) = (owner.clone(), id.clone(), input.clone(), auto.clone());
            let checked = auto.clone();
            dialog
                .title(if id.is_some() { "Execution Settings" } else { "Cycle Settings" })
                .child(components::form_row("Title", Input::new(&input)))
                .when(id.is_none(), |d| {
                    d.child(Checkbox::new("automatic").label("Continue Automatically").checked(auto.get()).on_click(move |b, w, _| {
                        checked.set(*b);
                        w.refresh()
                    }))
                })
                .child(Button::new("save-settings").label("Save").primary().on_click(move |_, w, cx| {
                    let name = input.read(cx).value().trim().to_owned();
                    if name.is_empty() {
                        return;
                    }
                    let _ = owner.update(cx, |this, cx| this.edit(id.clone(), Some(name), Some(auto.get()), None, cx));
                    w.close_dialog(cx)
                }))
        });
    }

    fn edit(&mut self, id: Option<String>, label: Option<String>, automatic: Option<bool>, archive: Option<bool>, cx: &mut Context<Self>) {
        let cycle = self.id.clone();
        self.command(
            "settings".into(),
            move |h| async move {
                let context = data::options(&h)?;
                if let Some(id) = id {
                    let resource = &h.client().executions;
                    let current = resource
                        .get_with(
                            &id,
                            api::ExecutionsGetOptions {
                                context: context.clone(),
                                ..Default::default()
                            },
                        )
                        .await?;
                    let mut value = current.value.ok_or_else(|| Status::not_found("Execution unavailable"))?;
                    if let Some(label) = label {
                        value.label = label
                    }
                    if let Some(archive) = archive {
                        value.archived = archive
                    }
                    resource.set_with(id, value, current.revision, api::ExecutionsSetOptions { context, ..Default::default() }).await?;
                } else {
                    let resource = &h.client().cycles;
                    let current = resource
                        .get_with(
                            &cycle,
                            api::CyclesGetOptions {
                                context: context.clone(),
                                ..Default::default()
                            },
                        )
                        .await?;
                    let mut value = current.value.ok_or_else(|| Status::not_found("Cycle unavailable"))?;
                    if let Some(label) = label {
                        value.label = label
                    }
                    if let Some(archive) = archive {
                        value.archived = archive
                    }
                    if let Some(auto) = automatic {
                        value.continue_automatically = auto
                    }
                    resource.set_with(cycle, value, current.revision, api::CyclesSetOptions { context, ..Default::default() }).await?;
                }
                Ok(None)
            },
            cx,
        )
    }
}
