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
    Settings,
    Archive(bool),
    Delete(Vec<String>),
    New(String),
    Seal,
    Rerun,
    Follow,
    Library,
    Report,
    Move(bool),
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
            actions.push(("Move Up", Action::Move(false)));
            actions.push(("Move Down", Action::Move(true)));
            if !plan.cycle.sealed
                && n.newest
                && n.execution.as_ref().is_none_or(|e| e.summary.as_ref().is_some_and(|s| s.state() != api::ExecutionState::Open))
            {
                actions.push(("New Execution", Action::New(n.case.case_id.clone())));
            }
            if let Some(summary) = n.execution.as_ref().and_then(|e| e.summary.as_ref()) {
                actions.push(("Execution Settings", Action::Settings));
                if summary.state() != api::ExecutionState::Open {
                    actions.push(("Download Report", Action::Report));
                    actions.push((if summary.archived { "Unarchive" } else { "Archive" }, Action::Archive(!summary.archived)));
                }
            }
            let selected = |r: &Node| if self.marked.contains(n.key()) { self.marked.contains(r.key()) } else { r.key() == n.key() };
            let cases: Vec<_> = plan.rows.iter().filter(|r| selected(r)).collect();
            if !plan.cycle.sealed && cases.iter().all(|r| r.newest && r.case.actions.as_ref().is_some_and(|a| a.delete)) {
                actions.push((
                    if cases.len() == 1 { "Delete Case" } else { "Delete Selected Cases" },
                    Action::Delete(cases.iter().map(|r| r.case.case_id.clone()).collect()),
                ));
            }
        } else {
            actions.push(("Cycle Settings", Action::Settings));
            actions.push((if self.follow { "Stop Following" } else { "Follow Active Execution" }, Action::Follow));
            actions.push(("Rerun Cycle", Action::Rerun));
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
        let automatic = plan.cycle.continue_automatically;
        let key = node.map(Node::key).map(str::to_owned);
        Button::new(SharedString::from(format!("menu-{}", key.as_deref().unwrap_or("cycle"))))
            .small()
            .ghost()
            .label("…")
            .tooltip(if node.is_some() { "Case Actions" } else { "Cycle Actions" })
            .dropdown_menu(move |mut menu, _, _| {
                for (label, action) in &actions {
                    let label = *label;
                    let (owner, action, name, key, id) = (owner.clone(), action.clone(), name.clone(), key.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            let cycle = this.id.clone();
                            match action.clone() {
                                Action::Move(down) => this.reorder(key.as_deref().unwrap(), down, cx),
                                Action::Follow => {
                                    this.follow = !this.follow;
                                    this.sync(w, cx)
                                }
                                Action::Report => this.download(id.clone(), cx),
                                Action::Focus => this.navigate(
                                    Route::Cycle {
                                        cycle,
                                        case: None,
                                        execution: this.selected.clone(),
                                        focus: !this.focus,
                                    },
                                    cx,
                                ),
                                Action::Library => this.navigate(Route::Library, cx),
                                Action::Settings => this.settings(id.clone(), name.clone(), automatic, w, cx),
                                Action::Archive(archive) => this.edit(id.clone(), None, None, Some(archive), cx),
                                Action::Rerun => {
                                    let session = this.session.clone();
                                    let name = name.clone();

                                    let Some(h) = session.read(cx).client.clone() else { return };
                                    if !this.busy.insert("rerun".into()) {
                                        return;
                                    }
                                    client::unary(
                                        cx,
                                        async move {
                                            h.client()
                                                .cycles
                                                .create_with(
                                                    vec![],
                                                    dokime_sdk::Metadata {
                                                        label: format!("{} Rerun", name),
                                                        ..Default::default()
                                                    },
                                                    automatic,
                                                    cycle,
                                                    api::CyclesCreateOptions {
                                                        context: data::options(&h)?,
                                                        ..Default::default()
                                                    },
                                                )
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
                                                Err(e) => this.error = Some(e.message().into()),
                                            }
                                            cx.notify()
                                        },
                                    )
                                    .detach();
                                }
                                Action::New(case_id) => this.command(
                                    case_id.clone(),
                                    move |h| async move {
                                        let execution_id = harmos::client::request_id()?;
                                        h.client()
                                            .executions
                                            .create_with(
                                                cycle,
                                                vec![api::ExecutionBinding {
                                                    case_id,
                                                    execution_id: execution_id.clone(),
                                                }],
                                                api::ExecutionsCreateOptions {
                                                    context: data::options(&h)?,
                                                    ..Default::default()
                                                },
                                            )
                                            .await?;
                                        Ok(Some(execution_id))
                                    },
                                    cx,
                                ),
                                Action::Delete(_) | Action::Seal => {
                                    let owner = cx.weak_entity();
                                    let action = action.clone();
                                    components::Confirm {
                                        title: format!("{label}?").into(),
                                        description: if matches!(action, Action::Seal) {
                                            "Sealing ends the cycle and saves its evidence."
                                        } else {
                                            "The selected cases will be removed from this cycle."
                                        }
                                        .into(),
                                        action: label.into(),
                                        destructive: true,
                                    }
                                    .open(w, cx, move |_, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            let cycle = this.id.clone();
                                            let action = action.clone();
                                            this.command(
                                                label.into(),
                                                move |h| async move {
                                                    if let Action::Delete(cases) = action {
                                                        let mut tasks = tokio::task::JoinSet::new();
                                                        for case in cases {
                                                            let (h, cycle) = (h.clone(), cycle.clone());
                                                            tasks.spawn(async move {
                                                                h.client()
                                                                    .cases
                                                                    .delete_with(
                                                                        case,
                                                                        cycle,
                                                                        api::CasesDeleteOptions {
                                                                            context: data::options(&h)?,
                                                                            ..Default::default()
                                                                        },
                                                                    )
                                                                    .await
                                                            });
                                                        }
                                                        while let Some(result) = tasks.join_next().await {
                                                            result.map_err(|e| Status::internal(e.to_string()))??;
                                                        }
                                                    } else {
                                                        h.client()
                                                            .cycles
                                                            .seal_with(
                                                                cycle,
                                                                api::CyclesSealOptions {
                                                                    context: data::options(&h)?,
                                                                    ..Default::default()
                                                                },
                                                            )
                                                            .await?;
                                                    }
                                                    Ok(None)
                                                },
                                                cx,
                                            )
                                        });
                                    })
                                }
                            }
                        });
                    }));
                }
                menu
            })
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
