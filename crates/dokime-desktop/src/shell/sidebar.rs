// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Change, Projection, Session, Shell};
use crate::cycle::{
    Cycle,
    data::{self, Plan},
    prompts,
};
use crate::settings_page::{control_height, row_height};
use crate::{
    connection::host,
    route::{Command, Route},
    settings_page::file::Theme,
};
use component::{
    ActiveTheme, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::{DropdownMenu, PopupMenuItem},
    v_flex,
};
use dokime_client_internal::{CycleSummary, CyclesListOptions, PageRequest};
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashMap;

pub async fn cycles(host: host::Session) -> Result<Vec<CycleSummary>, tonic::Status> {
    let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
    let mut options = CyclesListOptions {
        context,
        at: None,
        page: Some(PageRequest { page_size: 256, ..Default::default() }),
    };
    let mut rows = vec![];
    loop {
        let reply = host.client().cycles.list_with(Default::default(), Default::default(), Default::default(), options.clone()).await?;
        rows.extend(reply.cycles);
        if reply.next_page_token.is_empty() {
            break;
        }
        options.at = reply.resolved_at;
        let page = options.page.as_mut().expect("cycle page");
        if page.page_token == reply.next_page_token {
            return Err(tonic::Status::data_loss("Cycle page repeated"));
        }
        page.page_token = reply.next_page_token;
    }
    rows.sort_by_key(|cycle| std::cmp::Reverse(cycle.created_at.map(|time| (time.seconds, time.nanos))));
    Ok(rows)
}

pub fn label(cycle: &CycleSummary) -> String {
    cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|label| !label.is_empty()).unwrap_or_else(|| "Untitled Cycle".into())
}

impl Shell {
    pub(super) fn sidebar(&self, collapsed: bool, cx: &Context<Self>) -> impl IntoElement {
        let current = &self.history.current;
        let unread = self.session.read(cx).inbox.read(cx).unread();
        let theme = self.settings.read(cx).personal.theme;
        let choices = [(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")];
        let row = |id: &'static str, name: &'static str, icon: Icon| {
            Button::new(id)
                .ghost()
                .small()
                .w_full()
                .h(row_height(cx))
                .px_2()
                .accessibility_label(id)
                .child(icon.small().text_color(cx.theme().muted_foreground))
                .when(collapsed, |b| b.tooltip(id))
                .when(!collapsed, |b| b.child(div().ml_1().flex_1().text_sm().child(name)))
        };
        let nav = |name, icon, command, active| {
            row(name, name, Icon::new(icon)).selected(active).on_click(cx.listener(move |this, _, w, cx| {
                this.close_drawer(w, cx);
                this.run_command(&command, w, cx);
            }))
        };
        let owner = cx.weak_entity();
        let theme_row = row("Theme", choices[theme as usize].1, Icon::empty().path("icons/sun-moon.svg"))
            .when(!collapsed, |b| b.child(div().text_xs().text_color(cx.theme().muted_foreground).child("Theme")))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                choices.into_iter().fold(menu, |menu, (choice, name)| {
                    let owner = owner.clone();
                    menu.item(PopupMenuItem::new(name).checked(choice == theme).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |this, cx| this.run_command(&Command::SetTheme(choice), w, cx));
                    }))
                })
            });
        let top = v_flex()
            .id("sidebar-pages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_2()
            .gap_1()
            .when(collapsed, |top| top.child(nav("Cycles", IconName::ListChecks, Command::OpenCycles, *current == Route::Cycles)))
            .when(!collapsed, |top| top.child(self.cycle_tree(cx)))
            .child(nav("Library", IconName::Library, Command::OpenLibrary, matches!(current, Route::Library | Route::Test(_))))
            .child(nav(
                "History",
                IconName::Clock,
                Command::OpenHistory,
                matches!(current, Route::History | Route::Detail { .. } | Route::Comparison { .. }),
            ));
        let footer = v_flex()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .p_2()
            .gap_1()
            .child(
                nav("Notifications", IconName::Bell, Command::OpenNotifications, *current == Route::Notifications)
                    .when(unread > 0 && !collapsed, |b| {
                        b.child(div().px_1p5().rounded_full().bg(cx.theme().muted).text_xs().child(unread.to_string()))
                    }),
            )
            .child(theme_row)
            .child(nav("Settings", IconName::Settings, Command::Settings(None), false));
        v_flex()
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .when(collapsed, |s| s.w(row_height(cx) + cx.theme().font_size + px(1.)))
            .when(!collapsed, |s| s.w_full())
            .child(top)
            .child(footer)
    }
}

pub(super) struct Tree {
    closed: bool,
    expanded: HashMap<String, Entity<Projection<Plan>>>,
    pub(super) live: HashMap<String, Entity<Projection<Plan>>>,
    cursor: usize,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    pub(super) prompts: Entity<Projection<Vec<dokime_client_internal::PromptView>>>,
}

impl Tree {
    pub fn new(session: &Entity<Session>, cx: &mut Context<Shell>) -> Self {
        let prompts = Projection::load(session, &[Change::Runtime], |h| prompts::load(h, None, true), cx);
        cx.observe(&prompts, |_, _, cx| cx.notify()).detach();
        cx.subscribe(session, |this, _, event: &Change, cx| {
            if *event == Change::Connection {
                this.tree.expanded.clear();
                this.tree.live.clear();
                this.tree.cursor = 0;
                cx.notify()
            }
        })
        .detach();
        Self {
            closed: false,
            expanded: HashMap::new(),
            live: HashMap::new(),
            cursor: 0,
            focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            prompts,
        }
    }
}

impl Shell {
    fn cycle_page(&self, id: &str) -> Option<Entity<Cycle>> {
        if !matches!(&self.history.current,Route::Cycle{cycle,..} if cycle==id) {
            return None;
        }
        self.page.clone().downcast().ok()
    }

    pub(super) fn attach_cycle(&mut self, cx: &mut Context<Self>) {
        if let Route::Cycle { cycle, .. } = &self.history.current
            && let Some(page) = self.cycle_page(cycle)
        {
            self.tree.closed = false;
            let plan = page.read(cx).plan.clone();
            cx.observe(&plan, |_, _, cx| cx.notify()).detach();
            if let Some(live) = self.tree.live.get_mut(cycle) {
                *live = plan.clone();
            }
            self.tree.expanded.insert(cycle.clone(), plan);
            cx.observe(&page, |_, _, cx| cx.notify()).detach();
        }
    }

    fn plan(&self, id: &str, cx: &mut Context<Self>) -> Entity<Projection<Plan>> {
        if let Some(page) = self.cycle_page(id) {
            return page.read(cx).plan.clone();
        }
        if let Some(plan) = self.tree.live.get(id).or_else(|| self.tree.expanded.get(id)) {
            return plan.clone();
        }
        let id = id.to_owned();
        let plan = Projection::load(&self.session, &[Change::Runtime], move |h| data::plan(h, id.clone()), cx);
        cx.observe(&plan, |_, _, cx| cx.notify()).detach();
        plan
    }

    pub(super) fn watch_runs(&mut self, cx: &mut Context<Self>) {
        let live: Vec<_> = self.live_cycles(cx).map(|c| c.cycle_id.clone()).collect();
        self.tree.live.retain(|id, _| live.contains(id));
        for id in live {
            if !self.tree.live.contains_key(&id) {
                let plan = self.plan(&id, cx);
                self.tree.live.insert(id, plan);
            }
        }
    }

    fn fold(&mut self, id: String, cx: &mut Context<Self>) {
        if self.tree.expanded.remove(&id).is_none() {
            let plan = self.plan(&id, cx);
            self.tree.expanded.insert(id, plan);
        }
        cx.notify()
    }

    fn folders<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = (usize, &'a CycleSummary, Option<&'a Plan>)> {
        let mut index = 0;
        self.cycles
            .read(cx)
            .value
            .iter()
            .flatten()
            .filter(|c| !c.sealed && !c.archived || matches!(&self.history.current,Route::Cycle{cycle,..} if cycle==&c.cycle_id))
            .map(move |c| {
                let plan = self.tree.expanded.get(&c.cycle_id).and_then(|p| p.read(cx).value.as_ref());
                let start = index;
                index += 1 + plan.map_or(0, |p| p.rows.len());
                (start, c, plan)
            })
    }

    fn activate(&mut self, index: usize, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some((start, cycle, plan)) = self.folders(cx).take_while(|(start, _, _)| *start <= index).last() else { return };
        let id = cycle.cycle_id.clone();
        let expanded = self.tree.expanded.contains_key(&id);
        let node = index.checked_sub(start + 1).and_then(|i| plan?.rows.get(i));
        let target = node.map(|n| n.key().to_owned());
        let case = node.map(|n| n.case.case_id.clone());
        let execution = node.and_then(|n| n.id().map(str::to_owned));
        let has_children = plan.is_some_and(|p| !p.rows.is_empty());
        let count = self.folders(cx).last().map_or(0, |(i, _, p)| i + p.map_or(0, |p| p.rows.len()));
        self.tree.cursor = match key {
            "up" => index.saturating_sub(1),
            "down" => (index + 1).min(count),
            "home" => 0,
            "end" => count,
            "left" if index != start => start,
            "right" if expanded && has_children && index == start => index + 1,
            "fold" | "left" | "right" => {
                if key == "fold" || index == start && (key == "left") == expanded {
                    self.fold(id, cx)
                }
                index
            }
            "enter" | "space" | "new" => {
                let route = Route::Cycle {
                    cycle: id.clone(),
                    case: case.clone(),
                    execution,
                    focus: false,
                };
                self.close_drawer(w, cx);
                if let Some(page) = self.cycle_page(&id) {
                    self.history.visit(route);
                    page.update(cx, |p, cx| p.select(target, w, cx));
                    self.tree.expanded.insert(id.clone(), page.read(cx).plan.clone());
                } else {
                    self.visit(route, w, cx)
                }
                if key == "new"
                    && let Some(case) = case
                    && let Some(page) = self.cycle_page(&id)
                {
                    page.update(cx, |p, cx| p.create(case, w, cx))
                }
                index
            }
            _ => return,
        };
        if !matches!(key, "enter" | "space" | "new") || w.viewport_size().width >= px(1000.) {
            w.focus(&self.tree.focus, cx);
        }
        if !matches!(key, "fold" | "enter" | "new") {
            self.tree.scroll.scroll_to_item(self.tree.cursor, ScrollStrategy::Center)
        }
        cx.notify()
    }

    fn cycle_tree(&self, cx: &Context<Self>) -> impl IntoElement {
        let count = self.folders(cx).last().map_or(0, |(i, _, p)| i + 1 + p.map_or(0, |p| p.rows.len()));
        let pending = self.tree.prompts.read(cx).value.as_ref().map_or(0, Vec::len);
        let toggle = if self.tree.closed { IconName::ChevronRight } else { IconName::ChevronDown };
        let root = h_flex()
            .gap_1()
            .h(row_height(cx))
            .child(
                Button::new("toggle-cycles")
                    .ghost()
                    .xsmall()
                    .size(control_height(cx).min(row_height(cx)))
                    .icon(toggle)
                    .tooltip("Toggle Cycles")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tree.closed = !this.tree.closed;
                        cx.notify()
                    })),
            )
            .child(
                h_flex()
                    .id("cycles")
                    .gap_2()
                    .flex_1()
                    .h_full()
                    .rounded_md()
                    .px_1()
                    .cursor_pointer()
                    .when(self.history.current == Route::Cycles, |d| d.bg(cx.theme().accent))
                    .child(Icon::new(IconName::ListChecks).small())
                    .child("Cycles")
                    .when(pending > 0, |d| {
                        d.child(
                            div()
                                .rounded_full()
                                .bg(cx.theme().warning)
                                .text_color(cx.theme().warning_foreground)
                                .px_2()
                                .text_xs()
                                .child(pending.to_string()),
                        )
                    })
                    .on_click(cx.listener(|this, _, w, cx| this.visit(Route::Cycles, w, cx))),
            );
        v_flex().w_full().min_w_0().gap_1().child(root).when(!self.tree.closed && count > 0, |d| {
            d.child(
                div()
                    .id("cycle-folders")
                    .track_focus(&self.tree.focus)
                    .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                        if !e.keystroke.modifiers.alt {
                            this.activate(this.tree.cursor.min(count - 1), e.keystroke.key.as_str(), w, cx)
                        }
                    }))
                    .child(
                        uniform_list("cycle-tree", count, cx.processor(Self::tree_rows))
                            .track_scroll(&self.tree.scroll)
                            .w_full()
                            .h(row_height(cx) * count.min(11) as f32),
                    ),
            )
        })
    }
    fn tree_rows(&mut self, range: std::ops::Range<usize>, w: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::with_capacity(range.len());
        for (start, c, plan) in self.folders(cx) {
            if start >= range.end {
                break;
            }
            let end = start + 1 + plan.map_or(0, |p| p.rows.len());
            let page = self.cycle_page(&c.cycle_id);
            let active = page.as_ref().map(|p| p.read(cx));
            for index in start.max(range.start)..end.min(range.end) {
                let node = index.checked_sub(start + 1).and_then(|i| plan?.rows.get(i));
                let selected = active.is_some_and(|p| {
                    p.selected.as_deref() == node.map(data::Node::key) || node.is_some_and(|n| p.marked.contains(n.key()))
                });
                let waiting = self
                    .tree
                    .prompts
                    .read(cx)
                    .value
                    .iter()
                    .flatten()
                    .filter_map(|v| v.prompt.as_ref()?.scope.as_ref())
                    .any(|s| s.cycle_id.as_ref() == Some(&c.cycle_id) && node.is_none_or(|n| n.id() == s.execution_id.as_deref()));
                let open = self.tree.expanded.get(&c.cycle_id);
                let mut row = h_flex()
                    .id(("cycle-row", index))
                    .w_full()
                    .h(row_height(cx))
                    .gap_1()
                    .pr_1()
                    .rounded_sm()
                    .text_sm()
                    .cursor_pointer()
                    .hover(|d| d.bg(cx.theme().muted))
                    .when(selected, |d| d.bg(cx.theme().accent).font_weight(FontWeight::SEMIBOLD))
                    .when(self.tree.focus.is_focused(w) && self.tree.cursor == index, |d| d.border_1().border_color(cx.theme().primary));
                let (title, suffix, glyph, color) = if let Some(n) = node {
                    row = row.child(div().ml_3().w_4().h_full().border_l_1().border_color(cx.theme().border));
                    let (icon, tone) = match n.status() {
                        "Passed" => (IconName::CircleCheck, cx.theme().success),
                        "Failed" | "Blocked" => (IconName::CircleX, cx.theme().danger),
                        "Running" | "Finalizing" => (IconName::CirclePlay, cx.theme().primary),
                        "Stopped" | "Cancelled" => (IconName::CircleStop, cx.theme().muted_foreground),
                        _ => (IconName::Circle, cx.theme().muted_foreground),
                    };
                    (active.and_then(|p| p.labels.get(n.key())).unwrap_or(&n.title).clone(), format!("#{}", n.ordinal), icon, tone)
                } else {
                    row = row.aria_expanded(open.is_some()).font_weight(FontWeight::MEDIUM).child(
                        Button::new(("fold", index))
                            .xsmall()
                            .size(control_height(cx).min(row_height(cx)))
                            .ghost()
                            .icon(if open.is_some() { IconName::ChevronDown } else { IconName::ChevronRight })
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.activate(index, "fold", w, cx)
                            })),
                    );
                    let sealed = plan.map_or_else(
                        || c.result.as_ref().map_or(0, |r| (r.passed + r.failed + r.blocked + r.skipped) as usize),
                        |p| p.sealed_cases,
                    );
                    let icon = if c.sealed {
                        IconName::FolderCheck
                    } else if c.running_count > 0 {
                        IconName::FolderDot
                    } else if open.is_some() {
                        IconName::FolderOpen
                    } else {
                        IconName::Folder
                    };
                    let suffix = if open.is_some_and(|p| p.read(cx).error.is_some()) {
                        "Retry".into()
                    } else if open.is_some() && plan.is_none() {
                        "…".into()
                    } else {
                        format!("{sealed}/{}", c.case_count)
                    };
                    (label(c), suffix, icon, cx.theme().muted_foreground)
                };
                let (glyph, color) = if waiting {
                    (if node.is_some() { IconName::CircleAlert } else { IconName::FolderDot }, cx.theme().warning)
                } else if selected && active.is_some_and(|p| p.follow) {
                    (IconName::CirclePlay, cx.theme().primary)
                } else {
                    (glyph, color)
                };
                row = row
                    .aria_selected(selected)
                    .aria_label(if node.is_some() { format!("{title} {suffix}") } else { title.clone() })
                    .child(Icon::new(glyph).small().text_color(color))
                    .child(div().flex_1().min_w_0().truncate().child(title));
                if node.is_some_and(|n| n.can_create(c)) {
                    row = row.child(
                        Button::new(("add", index))
                            .ghost()
                            .xsmall()
                            .size(control_height(cx).min(row_height(cx)))
                            .icon(IconName::Plus)
                            .tooltip("New Execution")
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.activate(index, "new", w, cx)
                            })),
                    );
                }
                rows.push(
                    row.child(div().text_xs().text_color(cx.theme().muted_foreground).child(suffix))
                        .on_click(cx.listener(move |this, _, w, cx| this.activate(index, "enter", w, cx)))
                        .test_support()
                        .into_any_element(),
                );
            }
        }
        rows
    }
}
