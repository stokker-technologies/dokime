// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Shell, sidebar};
use crate::{
    route::{Route, Section},
    settings_page::control_height,
};
use dokime_client_internal::{CycleStatus, SyncState};
use dokime_presentation::cycle::{Status, Tone};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::DropdownMenu,
        popover::Popover,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};

impl Shell {
    fn run_indicator(&self, cx: &App) -> Option<(&'static str, String, Route)> {
        let count = self.running(cx);
        let cycle = self.live_cycles(cx).next()?;
        let mut label = sidebar::label(cycle);
        let mut state = if cycle.status() == CycleStatus::Paused { "Paused" } else { "Running" };
        let mut route = Route::Cycle {
            cycle: cycle.cycle_id.clone(),
            case: None,
            execution: None,
            focus: false,
        };
        let latest = self
            .tree
            .live
            .values()
            .filter_map(|plan| plan.read(cx).value.as_ref())
            .flat_map(|plan| plan.rows.iter().map(move |node| (plan, node)))
            .filter(|(_, node)| matches!(node.status(), Status::Running | Status::Finalizing))
            .max_by_key(|(_, node)| node.execution.as_ref().and_then(|e| e.started_at).map(|t| (t.seconds, t.nanos)));
        if let Some((plan, node)) = latest
            && let Some(e) = &node.execution
        {
            let waiting = self
                .tree
                .prompts
                .read(cx)
                .value
                .iter()
                .flatten()
                .filter_map(|v| v.prompt.as_ref()?.scope.as_ref()?.execution_id.as_deref())
                .any(|id| Some(id) == node.id());
            state = if waiting {
                "Waiting"
            } else if plan.cycle.status() == CycleStatus::Paused {
                "Paused"
            } else {
                node.status().label()
            };
            label = format!("{} / {}", sidebar::label(&plan.cycle), node.title);
            if let Some(p) = &e.progress
                && p.total > 0
            {
                label.push_str(&format!(" / {:.0}%", 100. * p.completed.min(p.total) as f64 / p.total as f64));
            }
            route = Route::Cycle {
                cycle: plan.cycle.cycle_id.clone(),
                case: Some(node.case.case_id.clone()),
                execution: node.id().map(str::to_owned),
                focus: false,
            };
        }
        if count > 1 {
            label.push_str(&format!(" +{}", count - 1));
            route = Route::Cycles;
        }
        Some((state, label, route))
    }

    pub(super) fn status(&self, width: Pixels, cx: &Context<Self>) -> Div {
        let session = self.session.read(cx);
        let settings = self.settings.read(cx);
        let height = control_height(cx) + px(1.);
        let button = |id: &'static str| Button::new(id).ghost().small().h(height - px(1.)).px_1p5();
        let (state, color) = if session.client.is_none() {
            ("Offline", cx.theme().danger)
        } else if session.stale {
            ("Reconnecting", cx.theme().warning)
        } else {
            ("Connected", cx.theme().success)
        };
        let backend = session.status.connection.backend.as_ref().map_or("Backend", |b| b.display_name.as_str());
        let connection = format!("{backend} · {state}");
        let mut attention: Vec<_> = self
            .tree
            .prompts
            .read(cx)
            .value
            .iter()
            .flatten()
            .filter_map(|view| {
                let prompt = view.prompt.as_ref()?;
                let title = prompt
                    .definition
                    .as_ref()
                    .and_then(|d| d.metadata.as_ref())
                    .map(|m| m.label.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Input Needed".into());
                let route = prompt
                    .scope
                    .as_ref()
                    .and_then(|scope| {
                        Some(Route::Cycle {
                            cycle: scope.cycle_id.clone()?,
                            case: scope.case_id.clone(),
                            execution: scope.execution_id.clone(),
                            focus: false,
                        })
                    })
                    .unwrap_or(Route::Cycles);
                Some((title, route))
            })
            .collect();
        attention.extend(settings.failures(cx));
        let mut operations = vec![];
        if let Some(phase) = session.status.phase.as_deref() {
            let label = match phase {
                "archiving" => "Backing Up Storage",
                "deleting" => "Deleting Local Storage",
                "stopping" => "Stopping Backend",
                "storage" => "Opening Storage",
                "plugins" => "Loading Plugins",
                "sidecars" => "Starting Sidecars",
                _ => "Starting Backend",
            };
            operations.push(
                session
                    .status
                    .archived_bytes
                    .map_or_else(|| label.to_string(), |n| format!("{label} · {}", dokime_presentation::artifacts::size(n))),
            );
        }
        if let Some(sync) = session.runtime.as_ref().and_then(|r| r.sync.as_ref())
            && matches!(sync.state(), SyncState::Syncing | SyncState::Failed)
        {
            let state = if sync.state() == SyncState::Failed { "Sync Failed" } else { "Syncing" };
            operations.push(format!("{state} · {} Sent · {} Received", sync.pushed, sync.pulled));
        }
        let unseen = self.console.read(cx).unseen;
        let mut room = width / cx.theme().font_size;
        if !attention.is_empty() {
            room -= 10.;
        }
        if !operations.is_empty() {
            room -= 10.;
        }
        let owner = cx.weak_entity();
        let run = self.run_indicator(cx);
        let mut bar = h_flex()
            .w_full()
            .flex_shrink_0()
            .h(height)
            .bg(cx.theme().background)
            .px_2()
            .gap_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_size(rems(0.8))
            .text_color(cx.theme().muted_foreground)
            .whitespace_nowrap();
        if let Some((state, label, route)) = run {
            // Coloured and iconed like the status pills; a click opens that execution.
            let (icon, tone) = match state {
                "Waiting" => (IconName::CircleAlert, Tone::Warning),
                "Paused" => (IconName::CirclePause, Tone::Warning),
                _ => (IconName::CirclePlay, Tone::Active),
            };
            let color = crate::components::tone_color(tone, cx);
            let name = format!("{state} · {label}");
            bar = bar.child(
                button("run")
                    .flex_shrink_1()
                    .max_w(rems(28.))
                    .min_w_0()
                    .accessibility_label(name.clone())
                    .when(name.chars().count() > 44, |b| b.tooltip(name.clone()))
                    .child(Icon::new(icon).xsmall().text_color(color))
                    .child(div().text_color(color).font_weight(FontWeight::MEDIUM).child(state))
                    .child(div().min_w_0().truncate().child(format!("· {label}")))
                    .on_click(cx.listener(move |this, _, w, cx| this.visit(route.clone(), w, cx))),
            );
        } else if self.cycles.read(cx).error.is_some() {
            bar = bar.child(div().px_1p5().min_w_0().truncate().child("Execution Status Unavailable"));
        }
        bar = bar.child(
            button("connection-status")
                .tooltip(connection.clone())
                .accessibility_label(connection.clone())
                .child(div().rounded_full().flex_shrink_0().size(rems(0.4)).bg(color))
                .child(state)
                .on_click(cx.listener(|this, _, w, cx| this.visit(Route::Settings(Section::Connection), w, cx))),
        );
        bar = bar.child(div().flex_1());
        if let Some(first) = operations.first() {
            let title = if operations.len() > 1 { format!("{} Operations", operations.len()) } else { first.clone() };
            let trigger = button("operations")
                .icon(IconName::RefreshCw)
                .tooltip(title.clone())
                .when(room >= 40., |b| b.max_w(rems(14.)).label(title));
            bar = bar.child(
                Popover::new("backend-operations")
                    .anchor(Anchor::BottomRight)
                    .trigger(trigger)
                    .content(move |_, _, _| v_flex().gap_2().child("Backend Operations").children(operations.clone())),
            );
        }
        if !attention.is_empty() {
            let trigger = button("attention")
                .label(if width / cx.theme().font_size < 33. {
                    format!("{} Alerts", attention.len())
                } else {
                    format!("{} Needing Attention", attention.len())
                })
                .text_color(cx.theme().warning);
            bar = bar.child(trigger.dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                attention.iter().fold(menu.scrollable(true), |menu, (title, route)| {
                    let (owner, route) = (owner.clone(), route.clone());
                    menu.item(crate::components::menu_item(title.clone()).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |this, cx| this.visit(route.clone(), w, cx));
                    }))
                })
            }));
        }
        if room >= 53. && session.client.is_some() {
            let open: Vec<_> = self.cycles.read(cx).value.iter().flatten().filter(|c| !c.archived && !c.sealed).collect();
            let current =
                open.iter().find(|c| Some(&c.cycle_id) == self.active_cycle.as_ref()).or_else(|| open.first().filter(|_| open.len() == 1));
            let label = current.map_or_else(
                || if open.is_empty() { "No Open Cycles".into() } else { "Choose Active Cycle".into() },
                |c| sidebar::label(c),
            );
            let options: Vec<_> =
                open.iter().map(|c| (sidebar::label(c), c.cycle_id.clone(), current.is_some_and(|a| a.cycle_id == c.cycle_id))).collect();
            let owner = cx.weak_entity();
            bar = bar.child(
                button("active-cycle")
                    .max_w(rems(13.))
                    .icon(IconName::FolderOpen)
                    .tooltip("Active Cycle")
                    .label(label)
                    .dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                        options.iter().fold(menu.scrollable(true), |menu, (name, id, checked)| {
                            let (owner, id) = (owner.clone(), id.clone());
                            menu.item(crate::components::menu_item(name.clone()).checked(*checked).on_click(move |_, w, cx| {
                                let _ = owner.update(cx, |this, cx| {
                                    this.visit(
                                        Route::Cycle {
                                            cycle: id.clone(),
                                            case: None,
                                            execution: None,
                                            focus: false,
                                        },
                                        w,
                                        cx,
                                    )
                                });
                            }))
                        })
                    }),
            );
        }
        bar.child(
            button("console")
                .icon(IconName::Terminal)
                .selected(self.console.read(cx).visible)
                .tooltip("Console")
                .when(unseen > 0, |b| b.child(div().rounded_full().size(rems(0.4)).bg(cx.theme().primary)))
                .on_click(cx.listener(|this, _, w, cx| this.toggle_console(w, cx))),
        )
    }
}
