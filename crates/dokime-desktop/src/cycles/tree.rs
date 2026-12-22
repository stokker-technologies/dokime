// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use component::{checkbox::Checkbox, date_picker::DatePicker, input::Input};
use dokime_presentation::{
    cycle::{self, Tone},
    format,
};

use super::*;
use crate::cycle::{
    Cycle,
    data::{self, Plan},
    prompts,
};
use crate::{
    client,
    cycles::{self as browser, Cycles},
    state::{Change, Projection, Session},
};
use dokime_client_internal as api;
use gpui_kit::base::TestSupportExt;
use std::collections::{HashMap, HashSet};

/// The Cycles page width from which Status, Progress, Operator and Time get their own columns.
const WIDE: Pixels = px(860.);

#[derive(Default)]
struct Results {
    open: Option<Vec<CycleSummary>>,
    earlier: Vec<CycleSummary>,
    next: [browser::Cursor; 2],
    headings: HashMap<String, String>,
    error: Option<String>,
    task: Option<Task<()>>,
    generation: u64,
}

type Page = (Option<Vec<CycleSummary>>, api::CyclesListResponse, api::CyclesListResponse, Vec<CycleSummary>);
impl Results {
    fn apply(&mut self, generation: u64, more: bool, result: Result<Page, tonic::Status>) -> bool {
        if self.generation != generation {
            return false;
        }
        self.task = None;
        match result {
            Err(e) => self.error = Some(crate::client::reason(&e).into()),
            Ok((open, sealed, archived, parents)) => {
                if !more {
                    self.open = open;
                    self.earlier.clear()
                }
                for (i, page) in [sealed, archived].into_iter().enumerate() {
                    self.earlier.extend(page.cycles);
                    self.next[i] = (page.resolved_at, page.next_page_token);
                }
                for c in parents {
                    if c.sealed || c.archived { self.earlier.push(c) } else { self.open.get_or_insert_default().push(c) }
                }
                for group in self.open.iter_mut().chain([&mut self.earlier]) {
                    group.sort_by(|a, b| {
                        (b.updated_at.map(|t| (t.seconds, t.nanos)), &b.cycle_id)
                            .cmp(&(a.updated_at.map(|t| (t.seconds, t.nanos)), &a.cycle_id))
                    });
                    group.dedup_by(|a, b| a.cycle_id == b.cycle_id);
                }
                self.headings.clear();
                let mut previous = String::new();
                for cycle in &self.earlier {
                    let title = heading(cycle);
                    if previous != title {
                        self.headings.insert(cycle.cycle_id.clone(), title.clone());
                        previous = title;
                    }
                }
            }
        }
        true
    }
}

#[core::prelude::v1::test]
fn late_page_cannot_replace_current_query() {
    let mut rows = Results { generation: 2, ..Default::default() };
    let current = CycleSummary {
        cycle_id: "current".into(),
        ..Default::default()
    };
    rows.apply(2, false, Ok((Some(vec![current]), Default::default(), Default::default(), vec![])));
    rows.apply(1, false, Ok(Page::default()));
    assert_eq!(rows.open.unwrap()[0].cycle_id, "current");
}

pub(in crate::shell) struct Tree {
    closed: bool,
    earlier: bool,
    expanded: HashMap<String, Entity<Projection<Plan>>>,
    folded: HashSet<String>,
    pub(in crate::shell) live: HashMap<String, Entity<Projection<Plan>>>,
    pub(in crate::shell) prompts: Entity<Projection<Vec<api::PromptView>>>,
    cursor: usize,
    focus: [FocusHandle; 2],
    scroll: [UniformListScrollHandle; 2],
    checked: Vec<String>,
    selected: Option<String>,
    filter: api::CycleFilter,
    date: &'static str,
    results: Results,
    page: Option<Entity<Cycles>>,
    open_ids: HashSet<String>,
    /// The Cycles page's own width, which decides whether the extra columns fit.
    width: crate::components::ContentWidth,
}
impl Tree {
    pub fn new(session: &Entity<Session>, cx: &mut Context<Shell>) -> Self {
        let prompts = Projection::load(session, &[Change::Runtime], |h| prompts::load(h, None, true), cx);
        cx.observe(&prompts, |_, _, cx| cx.notify()).detach();
        let owner = cx.entity();
        cx.defer(move |cx| {
            owner.update(cx, |this, cx| {
                this.attach_cycle(cx);
                this.fetch(false, cx)
            })
        });
        cx.subscribe(session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.tree.expanded.clear();
                this.tree.live.clear();
                this.tree.folded.clear();
                this.tree.checked.clear();
                this.tree.selected = None;
                this.tree.open_ids.clear();
                this.tree.earlier = false;
                this.reset(cx);
            }
        })
        .detach();
        Self {
            closed: false,
            earlier: false,
            expanded: HashMap::new(),
            folded: HashSet::new(),
            live: HashMap::new(),
            prompts,
            cursor: 0,
            focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            scroll: Default::default(),
            checked: vec![],
            selected: None,
            filter: Default::default(),
            date: "Any Time",
            results: Default::default(),
            page: None,
            open_ids: HashSet::new(),
            width: Default::default(),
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

    pub(in crate::shell) fn attach_cycle(&mut self, cx: &mut Context<Self>) {
        let owner = cx.entity();
        if let Ok(page) = self.page.clone().downcast::<Cycles>() {
            if let Some(existing) = &self.tree.page {
                self.page = existing.clone().into();
                return;
            }
            self.tree.page = Some(page.clone());
            page.update(cx, |p, cx| {
                p.owner = Some(owner.downgrade());
                cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            });
        } else if let Route::Cycle { cycle, case, execution, .. } = &self.history.current
            && let Some(page) = self.cycle_page(cycle)
        {
            self.tree.closed = false;
            self.tree.selected = execution.clone().or_else(|| case.clone());
            if let Some(case) = case {
                self.tree.folded.remove(case);
            }
            let id = cycle.clone();
            let mut revealed = false;
            let plan = page.read(cx).plan.clone();
            cx.observe(&plan, move |this, p, cx| {
                if !revealed
                    && this.cycle_page(&id).is_some()
                    && p.read(cx).value.as_ref().is_some_and(|p| p.cycle.sealed || p.cycle.archived)
                {
                    revealed = true;
                    this.tree.earlier = true;
                    if !this.tree.results.earlier.iter().any(|c| c.cycle_id == id) {
                        this.fetch(false, cx);
                    }
                }
                cx.notify();
            })
            .detach();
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

    pub(in crate::shell) fn watch_runs(&mut self, cx: &mut Context<Self>) {
        let live: Vec<_> = self.live_cycles(cx).map(|c| c.cycle_id.clone()).collect();
        let ids = self.cycles.read(cx).value.iter().flatten().map(|c| c.cycle_id.clone()).collect::<HashSet<_>>();
        if !self.tree.open_ids.is_subset(&ids) || self.tree.results.earlier.iter().any(|c| ids.contains(&c.cycle_id)) {
            self.fetch(false, cx);
        }
        self.tree.open_ids = ids;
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

    fn fetch(&mut self, more: bool, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let t = &mut self.tree;
        t.results.generation += 1;
        let generation = t.results.generation;
        let filter = t.filter.clone();
        let filtered = filter != Default::default();
        let next = t.results.next.clone();
        let size = if t.earlier || filtered { 64 } else { 1 };
        t.results.error = None;
        t.results.task = Some(client::unary(
            cx,
            async move {
                if !more && !filter.text.is_empty() {
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                }
                let load = |i: usize, sealed: bool| {
                    let cursor = next[i].clone();
                    let mut f = filter.clone();
                    let skip = more && cursor.1.is_empty() || !sealed && f.archive == Some(api::ArchiveScope::Unarchived as i32);
                    if !sealed {
                        f.archive = Some(api::ArchiveScope::Archived as i32)
                    } else {
                        f.archive.get_or_insert(api::ArchiveScope::All as i32);
                    }
                    let host = &host;
                    async move {
                        if skip {
                            return Ok(Default::default());
                        }
                        let selection = api::CycleSelection {
                            sealed: Some(sealed),
                            ..Default::default()
                        };
                        browser::read(host, f, selection, if more { cursor } else { Default::default() }, size).await
                    }
                };
                let open = async { if more || !filtered { Ok(None) } else { browser::read_open(&host, filter.clone()).await.map(Some) } };
                let parents =
                    async { if more || filter.text.is_empty() { Ok(vec![]) } else { browser::parents(&host, filter.clone()).await } };
                tokio::try_join!(open, load(0, true), load(1, false), parents)
            },
            move |this, result, cx| {
                let t = &mut this.tree;
                if t.results.apply(generation, more, result) && !more && filtered && !t.results.earlier.is_empty() {
                    t.earlier = true;
                }
                cx.notify()
            },
        ));
        cx.notify()
    }
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.tree.cursor = 0;
        self.tree.results = Results {
            generation: self.tree.results.generation,
            ..Default::default()
        };
        for scroll in &self.tree.scroll {
            scroll.scroll_to_item(0, ScrollStrategy::Top)
        }
        self.fetch(false, cx)
    }
    pub(crate) fn search_cycles(&mut self, text: String, cx: &mut Context<Self>) {
        if self.tree.filter.text != text {
            self.tree.filter.text = text;
            self.reset(cx)
        }
    }
    pub(crate) fn cycle_dates(&mut self, range: Option<(NaiveDate, NaiveDate)>, cx: &mut Context<Self>) {
        let midnight =
            |date: NaiveDate| Local.from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap()).earliest().map(std::time::SystemTime::from);
        self.tree.filter.created_after = range.and_then(|(a, _)| midnight(a)).map(Into::into);
        self.tree.filter.created_before =
            range.and_then(|(_, b)| midnight(b.succ_opt()?)).map(|end| (end - std::time::Duration::from_nanos(1)).into());
        self.reset(cx)
    }

    fn choose(&mut self, id: usize, value: i32, cx: &mut Context<Self>) {
        let f = &mut self.tree.filter;
        match id {
            0 => {
                if value == 0 {
                    f.statuses.clear()
                } else if f.statuses.contains(&value) {
                    f.statuses.retain(|s| *s != value)
                } else {
                    f.statuses.push(value)
                }
            }
            1 => {
                self.tree.date = DATES[value as usize];
                let today = Local::now().date_naive();
                let days = [0, 1, 7, 30, 0][value as usize];
                self.cycle_dates((days > 0).then(|| (today - chrono::Duration::days(days - 1), today)), cx);
                return;
            }
            _ => f.archive = (value != 0).then_some(value),
        }
        self.reset(cx)
    }
    pub(crate) fn cycles_page(&self, page: &Cycles, w: &Window, cx: &Context<Self>) -> AnyElement {
        let t = &self.tree;
        let r = &t.results;
        let f = &t.filter;
        let mut bar = h_flex()
            .gap_2()
            .child(div().flex_1().min_w_0().child(Input::new(&page.search).min_h(crate::settings_page::control_height(cx))));
        if t.checked.len() >= 2 {
            bar = bar.child(
                Button::new("compare")
                    .min_h(crate::settings_page::control_height(cx))
                    .icon(IconName::Columns2)
                    .label(format!("Compare ({})", t.checked.len()))
                    .on_click(cx.listener(|this, _, w, cx| this.visit(Route::Comparison { executions: this.tree.checked.clone() }, w, cx))),
            )
        }
        bar = bar.child(
            Button::new("new")
                .min_h(crate::settings_page::control_height(cx))
                .primary()
                .icon(IconName::Plus)
                .label("New Cycle")
                .on_click(cx.listener(|this, _, w, cx| crate::library::new_cycle(this.session.clone(), w, cx))),
        );
        let mut pills = h_flex().gap_2().flex_wrap();
        let states = (1..=api::CycleStatus::Failed as i32)
            .filter_map(|i| api::CycleStatus::try_from(i).ok())
            .map(|s| (s as i32, status(s), f.statuses.contains(&(s as i32))))
            .collect::<Vec<_>>();
        let dates = DATES.iter().enumerate().map(|(i, d)| (i as i32, d.to_string(), *d == t.date)).collect();
        let archive =
            [(0, "All"), (api::ArchiveScope::Archived as i32, "Archived Only"), (api::ArchiveScope::Unarchived as i32, "Unarchived")]
                .map(|(i, s)| (i, s.to_owned(), f.archive.unwrap_or(0) == i))
                .to_vec();
        for (i, (name, options)) in [("Status", states), ("Date", dates), ("Archived", archive)].into_iter().enumerate() {
            let selected = options.iter().filter(|(v, _, on)| *on && *v != 0).map(|(_, s, _)| s.as_str()).collect::<Vec<_>>().join(", ");
            let active = !selected.is_empty();
            let owner = cx.weak_entity();
            let pill = Button::new(name)
                .min_h(crate::settings_page::control_height(cx))
                .small()
                .label(if active { selected } else { name.into() })
                .icon(IconName::ChevronDown)
                .selected(active)
                .dropdown_menu(move |mut menu, _, _| {
                    for (value, label, on) in &options {
                        let owner = owner.clone();
                        let v = *value;
                        menu = menu.item(crate::components::menu_item(label.clone()).checked(*on).on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| s.choose(i, v, cx));
                        }));
                    }
                    menu
                });
            pills = pills.child(h_flex().child(pill).when(active, |d| {
                d.child(
                    Button::new(("clear", i))
                        .min_h(crate::settings_page::control_height(cx))
                        .ghost()
                        .small()
                        .icon(IconName::X)
                        .tooltip(format!("Clear {name}"))
                        .on_click(cx.listener(move |this, _, _, cx| this.choose(i, 0, cx))),
                )
            }));
        }
        if t.date == "Custom Range" {
            pills = pills.child(div().w_64().child(DatePicker::new(&page.range).small().min_h(crate::settings_page::control_height(cx))))
        }
        let mut body = v_flex().size_full().gap_3().child(bar).child(pills);
        let open = self.cycles.read(cx);
        if let Some(error) = r.error.clone().or_else(|| open.error.as_ref().map(|e| crate::client::reason(e).to_owned())) {
            body = body.child(
                h_flex().gap_2().child(error).child(
                    Button::new("retry")
                        .min_h(crate::settings_page::control_height(cx))
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
                ),
            );
        }
        if self.open_rows(cx).is_empty() && r.earlier.is_empty() {
            let search = page.search.clone();
            let loading = r.task.is_some() || open.loading();
            body = body
                .child(crate::components::notice(
                    if loading {
                        crate::components::Notice::Loading
                    } else if *f == Default::default() {
                        crate::components::Notice::Empty("No Cycles".into())
                    } else {
                        crate::components::Notice::Empty("No Matching Cycles".into())
                    },
                    cx,
                ))
                .when(!loading && *f != Default::default(), |d| {
                    d.child(Button::new("clear-filters").min_h(crate::settings_page::control_height(cx)).label("Clear Filters").on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.tree.filter = Default::default();
                            this.tree.date = DATES[0];
                            search.update(cx, |s, cx| s.set_value("", w, cx));
                            this.reset(cx)
                        }),
                    ))
                });
        } else {
            let wide = self.tree.width.get(w) >= WIDE;
            body = body
                .child(columns(
                    h_flex()
                        .pr_1()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(div().w(row_height(cx)).flex_none())
                        .child(div().flex_1().child("Name")),
                    wide,
                    ["Status", "Progress", "Operator", "Time"],
                ))
                .child(self.list(true, cx));
        }
        body.into_any_element()
    }
    fn open_rows<'a>(&'a self, cx: &'a App) -> &'a [CycleSummary] {
        if self.tree.filter == Default::default() { self.cycles.read(cx).value.as_deref() } else { self.tree.results.open.as_deref() }
            .unwrap_or_default()
    }

    /// The tree's rows. The sidebar (`full` false) lists only active cycles; finished ones live
    /// under Earlier on the Cycles page, where filters and search reach them.
    fn rows<'a>(&'a self, full: bool, cx: &'a App) -> Vec<Row<'a>> {
        let t = &self.tree;
        let mut rows = vec![];
        for (earlier, cycles) in [(false, self.open_rows(cx)), (true, t.results.earlier.as_slice())] {
            if earlier {
                if cycles.is_empty() || !full {
                    break;
                }
                rows.push(Row { depth: 1, ..Default::default() });
                if !t.earlier {
                    break;
                }
            }
            let depth = if earlier { 2 } else { 1 };
            for c in cycles {
                if earlier && let Some(title) = t.results.headings.get(&c.cycle_id) {
                    rows.push(Row {
                        heading: Some(title.as_str()),
                        depth,
                        ..Default::default()
                    });
                }
                let row = Row { cycle: Some(c), depth, ..Row::default() };
                rows.push(row);
                if let Some(plan) = t.expanded.get(&c.cycle_id).and_then(|p| p.read(cx).value.as_ref()) {
                    let mut attempts = HashMap::<_, Vec<_>>::new();
                    for n in &plan.rows {
                        attempts.entry(&n.case.case_id).or_default().push(n)
                    }
                    for n in plan.rows.iter().filter(|n| n.newest) {
                        let case = Row { node: Some(n), depth: depth + 1, ..row };
                        rows.push(case);
                        if n.id().is_some() && !t.folded.contains(&n.case.case_id) {
                            for node in &attempts[&n.case.case_id] {
                                rows.push(Row {
                                    node: Some(node),
                                    attempt: node.ordinal,

                                    depth: depth + 2,
                                    ..row
                                });
                            }
                        }
                    }
                }
            }
        }
        rows
    }

    fn activate(&mut self, index: usize, key: &str, full: bool, w: &mut Window, cx: &mut Context<Self>) {
        let rows = self.rows(full, cx);
        let Some(row) = rows.get(index) else { return };
        let cycle = row.cycle.map(|c| c.cycle_id.clone());
        let case = row.node.map(|n| n.case.case_id.clone());
        let execution = row.execution().and_then(|n| n.id()).map(str::to_owned);
        let expanded = row.expanded(&self.tree);
        let next = || (index + 1..rows.len()).find(|i| rows[*i].heading.is_none()).unwrap_or(index);
        let target = match key {
            "home" => 0,
            "end" => rows.len() - 1,
            "up" => (0..index).rev().find(|i| rows[*i].heading.is_none()).unwrap_or(index),
            "down" => next(),
            "left" if expanded != Some(true) => (0..index).rev().find(|i| rows[*i].depth < row.depth).unwrap_or(index),
            "right" if expanded != Some(false) => {
                if rows[next()].depth > row.depth {
                    next()
                } else {
                    index
                }
            }
            "fold" | "left" | "right" | "enter" | "space" | "new" => {
                if let Some(id) = cycle {
                    if matches!(key, "fold" | "left" | "right") {
                        if let Some(case) = case {
                            if !self.tree.folded.remove(&case) {
                                self.tree.folded.insert(case);
                            }
                        } else {
                            self.fold(id, cx)
                        }
                    } else {
                        self.tree.selected = execution.clone().or_else(|| case.clone());
                        let route = Route::Cycle {
                            cycle: id.clone(),
                            case: case.clone(),
                            execution: execution.clone(),
                            focus: false,
                        };
                        if let Some(page) = self.cycle_page(&id) {
                            self.history.visit(route);
                            page.update(cx, |p, cx| p.select(execution.or(case.clone()), w, cx));
                            self.tree.expanded.insert(id.clone(), page.read(cx).plan.clone());
                        } else {
                            self.visit(route, w, cx)
                        }
                        if key == "new"
                            && let Some(case) = case
                            && let Some(page) = self.cycle_page(&id)
                        {
                            self.tree.folded.remove(&case);
                            page.update(cx, |p, cx| p.create(case, w, cx));
                        }
                    }
                } else {
                    self.tree.earlier = !self.tree.earlier;
                }
                index
            }
            _ => return,
        };
        self.tree.cursor = target;
        if target != index {
            self.tree.scroll[full as usize].scroll_to_item(target, ScrollStrategy::Center)
        }
        if !full && w.viewport_size().width >= px(1000.) || full && self.history.current == Route::Cycles {
            w.focus(&self.tree.focus[full as usize], cx)
        }
        cx.notify()
    }

    pub(super) fn cycle_tree(&self, cx: &Context<Self>) -> impl IntoElement {
        let pending = self.tree.prompts.read(cx).value.as_ref().map_or(0, Vec::len);
        let root = h_flex()
            .id("cycles")
            .gap_1()
            .text_sm()
            .h(row_height(cx))
            .rounded(cx.theme().radius)
            .cursor_pointer()
            .when(self.history.current == Route::Cycles, |r| r.bg(cx.theme().accent))
            .child(
                Button::new("toggle-cycles")
                    .ghost()
                    .xsmall()
                    .w(slot(cx))
                    .h(row_height(cx))
                    .icon(chevron(!self.tree.closed))
                    .tooltip("Toggle Cycles")
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.tree.closed = !this.tree.closed;
                        cx.notify()
                    })),
            )
            .child(Icon::new(IconName::ListChecks).small())
            .child(div().ml_1().text_base().child("Cycles"))
            .when(pending > 0, |d| d.child(div().text_xs().text_color(cx.theme().warning).child(pending.to_string())))
            .on_click(cx.listener(|this, _, w, cx| this.visit(Route::Cycles, w, cx)));
        v_flex().w_full().min_w_0().child(root).when(!self.tree.closed, |d| d.child(self.list(false, cx)))
    }

    fn list(&self, full: bool, cx: &Context<Self>) -> impl IntoElement {
        let count = self.rows(full, cx).len();
        let i = full as usize;
        div()
            .id(if full { "cycles-page" } else { "cycle-folders" })
            .role(Role::Tree)
            .aria_label(if full { "Cycles" } else { "Active Cycles" })
            .track_focus(&self.tree.focus[i])
            .when(full, |d| d.flex_1().min_h_0().relative().child(self.tree.width.probe(cx.entity_id())))
            .when(!full, |d| d.h(row_height(cx) * count.min(11) as f32))
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                if !e.keystroke.modifiers.alt {
                    this.activate(this.tree.cursor.min(count.saturating_sub(1)), &e.keystroke.key, full, w, cx)
                }
            }))
            .child(
                uniform_list(
                    if full { "cycles-list" } else { "cycle-tree" },
                    count,
                    cx.processor(move |this, range, w, cx| this.tree_rows(range, count, full, w, cx)),
                )
                .track_scroll(&self.tree.scroll[i])
                .size_full(),
            )
    }
    fn tree_rows(
        &mut self, range: std::ops::Range<usize>, count: usize, full: bool, w: &mut Window, cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = &self.tree;
        let r = &t.results;
        let more = r.next.iter().any(|(_, token)| !token.is_empty());
        if t.earlier && more && range.end >= count && r.task.is_none() && r.error.is_none() {
            let owner = cx.entity();
            cx.defer(move |cx| {
                owner.update(cx, |this, cx| {
                    if this.tree.results.task.is_none() {
                        this.fetch(true, cx)
                    }
                })
            });
        }
        let wide = full && self.tree.width.get(w) >= WIDE;
        let rows = self.rows(full, cx);
        let muted = cx.theme().muted_foreground;
        range
            .filter_map(|index| {
                let item = rows.get(index)?;
                let n = item.node;
                let execution = item.execution();
                let detail = execution.and_then(|n| n.execution.as_ref());
                let page = item.cycle.and_then(|c| self.cycle_page(&c.cycle_id));
                let active = page.as_ref().map(|p| p.read(cx));
                let key = n.map(|n| if execution.is_some() { n.key() } else { n.case.case_id.as_str() });
                let selected = active.map_or_else(
                    || item.cycle.is_some_and(|c| Some(&c.cycle_id) == self.active_cycle.as_ref()) && t.selected.as_deref() == key,
                    |p| p.selected.as_deref() == key || key.is_some_and(|k| p.marked.contains(k)),
                );
                let expanded = item.expanded(t);
                let step = cx.theme().font_size * 0.875;
                let mut row = h_flex()
                    .id((if full { "page-row" } else { "cycle-row" }, index))
                    .h(row_height(cx))
                    .w_full()
                    .pr_1()
                    .rounded(cx.theme().radius)
                    .text_sm()
                    .when(selected, |d| d.bg(cx.theme().accent).font_weight(FontWeight::SEMIBOLD))
                    .when(t.focus[full as usize].is_focused(w) && t.cursor == index, |d| d.bg(cx.theme().secondary));
                // The Cycles page selects executions to compare in a leading column of its own, so a
                // checkbox never sits under Status where it reads like a status symbol.
                if full {
                    let id = execution.and_then(|n| n.id()).map(str::to_owned);
                    let check = h_flex().justify_center().w(row_height(cx)).h_full().flex_none().when_some(id, |d, id| {
                        d.child(
                            Checkbox::new("check")
                                .size(row_height(cx))
                                .items_center()
                                .justify_center()
                                .checked(t.checked.contains(&id))
                                .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                    cx.stop_propagation();
                                    if *on {
                                        this.tree.checked.push(id.clone())
                                    } else {
                                        this.tree.checked.retain(|key| key != &id)
                                    }
                                    cx.notify()
                                })),
                        )
                    });
                    row = row.child(check);
                }
                let lead = if full { row_height(cx) } else { px(0.) };
                let levels = item.depth - usize::from(full);
                for depth in 0..levels {
                    row = row.child(
                        div()
                            .absolute()
                            .left(lead + slot(cx) * 0.5 + step * depth as f32)
                            .h_full()
                            .border_l_1()
                            .border_color(cx.theme().border),
                    );
                }
                row = row.child(div().w(step * levels as f32).flex_none());
                if let Some(title) = &item.heading {
                    return Some(row.child(div().ml(slot(cx)).text_xs().text_color(muted).child((*title).to_owned())).into_any_element());
                }
                let button = |action: &'static str, icon| {
                    Button::new((action, index)).ghost().xsmall().w(slot(cx)).h(row_height(cx)).icon(icon).on_click(cx.listener(
                        move |this, _, w, cx| {
                            cx.stop_propagation();
                            this.activate(index, action, full, w, cx)
                        },
                    ))
                };
                row = if let Some(open) = expanded {
                    row.aria_expanded(open).child(button("fold", chevron(open)).tooltip("Toggle Group"))
                } else {
                    row.child(div().w(slot(cx)).flex_none())
                };
                let (name, icon, state, tone, progress) = if let Some(n) = n {
                    if execution.is_some() {
                        let status = n.status();
                        (
                            String::new(),
                            crate::components::status_icon(status),
                            status.label().to_owned(),
                            status.tone(),
                            detail
                                .and_then(|d| d.progress.as_ref())
                                .filter(|p| p.total > 0)
                                .map_or_else(String::new, |p| format!("{}/{}", p.completed, p.total)),
                        )
                    } else {
                        let status = cycle::case_status(n.case.status());
                        (n.title.clone(), IconName::ListChecks, status.label().to_owned(), status.tone(), String::new())
                    }
                } else if let Some(c) = item.cycle {
                    let icon = if c.sealed {
                        IconName::FolderCheck
                    } else if c.running_count > 0 {
                        IconName::FolderDot
                    } else if expanded == Some(true) {
                        IconName::FolderOpen
                    } else {
                        IconName::Folder
                    };
                    let progress = match t.expanded.get(&c.cycle_id).map(|p| p.read(cx)) {
                        Some(p) if p.error.is_some() => "Retry".into(),
                        Some(p) if p.value.is_none() => "…".into(),
                        p => format!(
                            "{}/{}",
                            p.and_then(|p| p.value.as_ref()).map_or_else(|| browser::sealed_cases(c), |p| p.sealed_cases as u64),
                            c.case_count
                        ),
                    };
                    let tone = match c.status() {
                        api::CycleStatus::Running => Tone::Active,
                        api::CycleStatus::Completed => Tone::Success,
                        api::CycleStatus::Failed => Tone::Failure,
                        _ => Tone::Neutral,
                    };
                    (label(c), icon, if c.archived { "Archived".into() } else { status(c.status()) }, tone, progress)
                } else {
                    (
                        "Earlier".into(),
                        IconName::Clock,
                        String::new(),
                        Tone::Neutral,
                        format!("{}{}", r.earlier.len(), if more { "+" } else { "" }),
                    )
                };
                let waiting = t.prompts.read(cx).value.iter().flatten().filter_map(|v| v.prompt.as_ref()?.scope.as_ref()).any(|s| {
                    s.cycle_id.as_ref() == item.cycle.map(|c| &c.cycle_id) && n.is_none_or(|n| n.id() == s.execution_id.as_deref())
                });
                let color = crate::components::tone_color(if waiting { Tone::Warning } else { tone }, cx);
                let elapsed =
                    detail.map(|e| cycle::progress(e, &[], Some(&std::time::SystemTime::now().into())).to_string()).unwrap_or_default();
                // An execution is named by its place among the case's runs; its outcome is the icon
                // and the Status column, never part of the name.
                let name = if execution.is_some() { format!("Execution {}", item.attempt) } else { name };
                let spoken =
                    if execution.is_some() { format!("{name} {}", if waiting { "Waiting" } else { &state }) } else { name.clone() };
                // Only a name long enough to be cut off by the sidebar gets a tooltip.
                if name.chars().count() > 24 {
                    let tip = name.clone();
                    row = row.tooltip(move |w, cx| component::tooltip::Tooltip::new(tip.clone()).build(w, cx));
                }
                row = row
                    .aria_selected(selected)
                    .aria_label(spoken)
                    .cursor_pointer()
                    .hover(|d| d.bg(cx.theme().muted))
                    .child(Icon::new(if waiting { IconName::CircleAlert } else { icon }).small().text_color(color))
                    .child(div().ml_1().flex_1().min_w_0().truncate().child(name));
                if n.is_some_and(|n| n.can_create(item.cycle.unwrap())) {
                    row = row.child(button("new", IconName::RotateCw).tooltip("Re-Run"));
                }
                let suffix = if !full && n.is_none() || item.cycle.is_none() {
                    progress.clone()
                } else if !full {
                    elapsed.clone()
                } else {
                    String::new()
                };
                if !suffix.is_empty() {
                    row = row.child(div().ml_1().flex_none().text_right().text_xs().text_color(muted).child(suffix));
                }
                if full && item.cycle.is_some() {
                    let operator = detail.and_then(|e| e.summary.as_ref()).map_or("", |s| s.operator.as_str());
                    let time = detail
                        .and_then(|e| e.finished_at.or(e.started_at))
                        .or_else(|| if n.is_none() { item.cycle?.updated_at } else { None })
                        .and_then(|t| Local.timestamp_opt(t.seconds, 0).single())
                        .map_or_else(String::new, |d| d.format("%Y-%m-%d %H:%M").to_string());
                    row = columns(
                        row,
                        wide,
                        [if waiting { "Waiting" } else { &state }, &progress, operator, if execution.is_some() { &elapsed } else { &time }],
                    );
                }
                Some(
                    row.on_click(cx.listener(move |this, _, w, cx| this.activate(index, "enter", full, w, cx)))
                        .test_support()
                        .into_any_element(),
                )
            })
            .collect()
    }
}

#[derive(Clone, Copy, Default)]
struct Row<'a> {
    cycle: Option<&'a CycleSummary>,
    node: Option<&'a data::Node>,
    depth: usize,
    attempt: usize,

    heading: Option<&'a str>,
}
impl<'a> Row<'a> {
    fn execution(&self) -> Option<&'a data::Node> {
        self.node.filter(|_| self.attempt > 0)
    }
    fn expanded(&self, t: &Tree) -> Option<bool> {
        match (self.cycle, self.node) {
            (_, Some(n)) => (self.attempt == 0 && n.id().is_some()).then(|| !t.folded.contains(&n.case.case_id)),
            (Some(c), _) => Some(t.expanded.contains_key(&c.cycle_id)),
            _ => Some(t.earlier),
        }
    }
}
const DATES: [&str; 5] = ["Any Time", "Today", "Last 7 Days", "Last 30 Days", "Custom Range"];
fn status(s: api::CycleStatus) -> String {
    format::title(&s.as_str_name().trim_start_matches("CYCLE_STATUS_").to_lowercase())
}
pub(super) fn slot(cx: &App) -> Pixels {
    cx.theme().font_size * 1.5
}
fn chevron(open: bool) -> IconName {
    if open { IconName::ChevronDown } else { IconName::ChevronRight }
}
fn columns<D: ParentElement>(mut row: D, wide: bool, values: [&str; 4]) -> D {
    for (i, value) in values.into_iter().enumerate() {
        if wide || i == 0 || i == 3 {
            row = row
                .child(div().w(rems([7., 6., 9., 10.][i])).flex_none().when(i == 3, |d| d.text_right()).truncate().child(value.to_owned()))
        }
    }
    row
}
fn heading(c: &CycleSummary) -> String {
    let today = Local::now().date_naive();
    let Some(date) = c.updated_at.and_then(|t| Local.timestamp_opt(t.seconds, 0).single()).map(|d| d.date_naive()) else {
        return "Undated".into();
    };
    match (today - date).num_days() {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ if date.iso_week() == today.iso_week() => "This Week".into(),
        _ => date.format("%B %Y").to_string(),
    }
}
