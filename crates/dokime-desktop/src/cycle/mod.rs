// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod actions;
pub(crate) mod data;
mod download;
mod evidence;
mod notes;
mod progress;
#[path = "../prompts/mod.rs"]
pub(crate) mod prompts;

use crate::{
    client, components,
    connection::host,
    history::evidence as tables,
    route::Route,
    state::{Change, Projection, Session},
};
use actions::Action;
use component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::DropdownMenu,
    v_flex,
};
use data::{Node, Plan};
use dokime_client_internal as api;
use dokime_presentation::cycle as model;
use evidence::Evidence;
use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use tonic::Status;

fn message(error: &Status) -> String {
    let mut detail = error.message();
    while detail.starts_with("Call ") || detail.starts_with("dokime.host.") {
        let Some((_, reason)) = detail.split_once(": ") else { break };
        detail = reason;
    }
    detail.to_owned()
}

pub struct Cycle {
    session: Entity<Session>,
    id: String,
    focus: bool,
    pub(crate) selected: Option<String>,
    pub(crate) marked: HashSet<String>,
    order: Vec<String>,
    pub(crate) follow: bool,
    pub(crate) plan: Entity<Projection<Plan>>,
    pending: Entity<Projection<Vec<api::PromptView>>>,
    history: Entity<Projection<Vec<api::PromptView>>>,
    forms: HashMap<String, Entity<prompts::Form>>,
    evidence: Option<Entity<Evidence>>,
    table: Option<Entity<component::table::TableState<tables::Evidence>>>,
    progress: Option<Entity<progress::Progress>>,
    pub(crate) labels: HashMap<String, String>,
    busy: HashSet<String>,
    error: Option<String>,
}

impl Cycle {
    pub fn new(session: Entity<Session>, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Route::Cycle { cycle, case, execution, focus } = route else { unreachable!() };
        let id = cycle.clone();
        let plan = Projection::load(&session, &[Change::Runtime], move |host| data::plan(host, cycle.clone()), cx);
        let mut previous = None;
        cx.observe_in(&plan, window, move |this, projection, w, cx| {
            if let Some(plan) = &projection.read(cx).value {
                let title =
                    plan.cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Cycle".into());
                let summary = plan
                    .cycle
                    .result
                    .as_ref()
                    .map(|r| format!("{} Passed · {} Failed · {} Blocked", r.passed, r.failed, r.blocked))
                    .unwrap_or_else(|| model::cases(plan.cycle.case_count));
                if previous.as_ref() != Some(&(title.clone(), summary.clone())) {
                    previous = Some((title.clone(), summary.clone()));
                    this.session.update(cx, |_, cx| {
                        cx.emit(crate::shell::PageHeader {
                            title: title.into(),
                            subtitle: summary.into(),
                            actions: vec![],
                        })
                    });
                }
            }
            this.sync(w, cx)
        })
        .detach();
        let questions = |pending, cx: &mut Context<Self>| {
            let id = id.clone();
            Projection::load(&session, &[Change::Runtime], move |h| prompts::load(h, Some(id.clone()), pending), cx)
        };
        let pending = questions(true, cx);
        let history = questions(false, cx);
        cx.observe(&history, |_, _, cx| cx.notify()).detach();
        cx.observe_in(&pending, window, |this, p, w, cx| {
            let views = p.read(cx).value.clone().unwrap_or_default();
            let mut forms = HashMap::new();
            for question in views.iter().filter_map(|v| v.prompt.as_ref()) {
                let key = question.prompt_id.clone();
                if let Some(form) = this.forms.remove(&key) {
                    forms.insert(key, form);
                } else if let Some(def) = &question.definition {
                    let prompt = def.clone();
                    forms.insert(key.clone(), cx.new(|cx| prompts::Form::new(this.session.clone(), key, prompt, w, cx)));
                }
            }
            this.forms = forms;
            cx.notify()
        })
        .detach();
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.busy.clear();
                this.error = None;
                this.evidence = None;
                this.table = None;
                this.progress = None;
                this.labels.clear();
                this.forms.clear();
                cx.notify();
            }
        })
        .detach();
        Self {
            session,
            id,
            focus,
            selected: execution.or(case),
            marked: HashSet::new(),
            order: vec![],
            follow: false,
            plan,
            pending,
            history,
            forms: HashMap::new(),
            evidence: None,
            table: None,
            progress: None,
            labels: HashMap::new(),
            busy: HashSet::new(),
            error: None,
        }
    }

    pub(crate) fn select(&mut self, key: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.follow = false;
        let mods = w.modifiers();
        if let Some(key) = &key
            && mods.shift
            && let Some(rows) = self.plan.read(cx).value.as_ref().map(|p| &p.rows)
            && let Some(start) = rows.iter().position(|r| Some(r.key()) == self.selected.as_deref())
            && let Some(end) = rows.iter().position(|r| r.key() == key)
        {
            self.marked = rows[start.min(end)..=start.max(end)].iter().map(|r| r.key().into()).collect();
        } else if let Some(key) = &key
            && (mods.control || mods.platform)
        {
            if self.marked.is_empty() {
                self.marked.extend(self.selected.clone())
            }
            if !self.marked.insert(key.clone()) {
                self.marked.remove(key);
            }
        } else {
            self.marked.clear()
        }
        self.selected = key;
        self.sync(w, cx)
    }

    pub(crate) fn create(&mut self, case: String, w: &mut Window, cx: &mut Context<Self>) {
        self.perform(Action::New(case), "New Execution", None, w, cx)
    }

    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = &self.plan.read(cx).value else {
            cx.notify();
            return;
        };
        if !self.order.is_empty() {
            let positions: HashMap<_, _> = self.order.iter().enumerate().map(|(i, k)| (k.as_str(), i)).collect();
            if !plan
                .rows
                .windows(2)
                .all(|r| positions.get(r[0].key()).unwrap_or(&usize::MAX) <= positions.get(r[1].key()).unwrap_or(&usize::MAX))
            {
                self.plan.update(cx, |state, _| {
                    if let Some(p) = state.value.as_mut() {
                        p.rows.sort_by_key(|r| positions.get(r.key()).copied().unwrap_or(usize::MAX))
                    }
                });
            }
        }
        let plan = self.plan.read(cx).value.as_ref().unwrap();
        if self.follow
            && let Some(active) = plan.rows.iter().find(|n| n.status() == model::Status::Running)
        {
            self.selected = Some(active.key().into())
        }
        let node = self.selected.as_deref().and_then(|key| plan.rows.iter().find(|r| r.key() == key || r.newest && r.case.case_id == key));
        if let Some(node) = node {
            self.selected = Some(node.key().into());
            if self.evidence.as_ref().is_none_or(|e| e.read(cx).key != node.key()) {
                let id = node.id().map(str::to_owned);
                let case = node.case.clone();
                self.progress = id.clone().map(|name| {
                    let view = cx.new(|cx| progress::Progress::new(&self.session, name.clone(), cx));
                    cx.observe(&view, |_, _, cx| cx.notify()).detach();
                    let detail = view.read(cx).detail.clone();
                    cx.observe(&detail, move |this, d, cx| {
                        if let Some(value) = d.read(cx).value.as_ref().and_then(|r| r.value.as_ref())
                            && !value.label.is_empty()
                        {
                            this.labels.insert(name.clone(), value.label.clone());
                        }
                        cx.notify()
                    })
                    .detach();
                    view
                });
                self.table = None;
                self.evidence = Some(cx.new(|cx| Evidence::new(&self.session, self.id.clone(), case, id, w, cx)));
            }
        } else {
            self.evidence = None;
            self.table = None;
            self.progress = None;
        }
        cx.notify()
    }

    fn command<F: Future<Output = Result<Option<String>, Status>> + Send + 'static>(
        &mut self, key: String, call: impl FnOnce(host::Session) -> F, cx: &mut Context<Self>,
    ) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        if !self.busy.insert(key.clone()) {
            return;
        }
        self.error = None;
        let generation = self.session.read(cx).status.connection.generation.clone();
        client::unary(cx, call(host), move |this, result, cx| {
            if this.session.read(cx).status.connection.generation != generation {
                return;
            }
            this.busy.remove(&key);
            match result {
                Ok(next) => {
                    if let Some(id) = next {
                        this.selected = Some(id);
                        this.follow = false;
                    }
                }
                Err(e) => this.error = Some(message(&e)),
            }
            this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
            cx.notify()
        })
        .detach();
        cx.notify()
    }

    fn reorder(&mut self, key: &str, down: bool, cx: &mut Context<Self>) {
        self.plan.update(cx, |state, _| {
            let Some(p) = &mut state.value else { return };
            let selected = |r: &Node| if self.marked.contains(key) { self.marked.contains(r.key()) } else { r.key() == key };
            move_rows(&mut p.rows, selected, down);
            self.order = p.rows.iter().map(|r| r.key().to_owned()).collect();
        });
        cx.notify()
    }
    fn controls(&self, plan: &Plan, node: Option<&Node>, cx: &Context<Self>) -> Div {
        let mut row = h_flex().gap_2().flex_wrap();
        let stale = self.session.read(cx).stale;
        let Some(n) = node else {
            if !plan.cycle.sealed {
                row = row.child(
                    Button::new("seal")
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(IconName::Lock)
                        .label("Seal Cycle")
                        .w(rems(12.))
                        .disabled(stale || self.busy.contains("Seal Cycle"))
                        .on_click(cx.listener(|this, _, w, cx| this.perform(Action::Seal, "Seal Cycle", None, w, cx))),
                );
            }
            return row;
        };
        if n.can_create(&plan.cycle) {
            let case = n.case.case_id.clone();
            return row.child(
                Button::new("new")
                    .min_h(crate::settings_page::control_height(cx))
                    .w(rems(12.))
                    .icon(IconName::Plus)
                    .label("New Execution")
                    .primary()
                    .disabled(stale || self.busy.contains(&case))
                    .on_click(cx.listener(move |this, _, w, cx| this.perform(Action::New(case.clone()), "New Execution", None, w, cx))),
            );
        }
        let Some(e) = self.progress.as_ref().and_then(|p| p.read(cx).execution(cx)).or(n.execution.as_ref()) else { return row };
        let Some(c) = e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref()) else { return row };
        if c.stop_requested || e.live_state() == api::LiveExecutionState::CleaningUp {
            return row;
        }
        for (verb, label, icon, enabled) in [
            ("Start", "Start", IconName::Play, c.can_start),
            ("Pause", "Pause Execution", IconName::Pause, c.can_pause && !c.paused),
            ("Resume", "Resume Execution", IconName::Play, c.can_resume && c.paused),
            ("Stop", if c.running { "Stop Execution" } else { "Cancel Execution" }, IconName::Square, c.can_stop),
        ] {
            if !enabled {
                continue;
            }
            let id = n.key().to_owned();
            row = row.child(
                Button::new(verb)
                    .min_h(crate::settings_page::control_height(cx))
                    .w(rems(12.))
                    .icon(icon)
                    .label(label)
                    .when(matches!(verb, "Start" | "Resume"), |b| b.primary())
                    .when(verb == "Stop", |b| b.danger())
                    .disabled(stale || self.busy.contains(&id))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let name = id.clone();
                        this.command(name.clone(), move |h| data::control(h, name, verb), cx)
                    })),
            );
        }
        row
    }

    fn questions(&self, plan: &Plan, cx: &Context<Self>) -> Div {
        let mut body = v_flex().gap_3();
        let pending = self.pending.read(cx);
        if let Some(error) = &pending.error {
            body = body.child(div().text_color(cx.theme().danger).child(message(error)))
        }
        let mut links = vec![];
        let mut open = false;
        for p in pending.value.iter().flatten().filter_map(|v| v.prompt.as_ref()) {
            let Some(def) = &p.definition else { continue };
            let owner = p.scope.as_ref().and_then(|s| s.execution_id.as_ref());
            if plan.cycle.sealed {
                continue;
            }
            if let Some(id) = owner {
                let Some(node) = plan.rows.iter().find(|n| n.id() == Some(id.as_str())) else { continue };
                if node.execution.as_ref().and_then(|e| e.summary.as_ref()).is_some_and(|s| s.state() != api::ExecutionState::Open) {
                    continue;
                }
                if self.selected.as_ref() != Some(id) {
                    let id = id.clone();
                    let label = self.labels.get(&id).unwrap_or(&node.title);
                    links.push(
                        Button::new(SharedString::from(p.prompt_id.clone()))
                            .min_h(crate::settings_page::control_height(cx))
                            .small()
                            .label(format!("Input Needed · {label}"))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.selected = Some(id.clone());
                                this.follow = false;
                                this.sync(w, cx)
                            })),
                    );
                    continue;
                }
            }
            if open {
                body =
                    body.child(div().text_sm().text_color(cx.theme().muted_foreground).child(format!("Waiting · {}", prompts::title(def))))
            } else if let Some(form) = self.forms.get(&p.prompt_id) {
                open = true;
                let tone = match def.level() {
                    dokime_sdk::Severity::Failure => cx.theme().danger,
                    dokime_sdk::Severity::Warning => cx.theme().warning,
                    _ => cx.theme().info,
                };
                body = body.child(components::card(
                    v_flex().gap_2().child(div().text_color(tone).text_sm().child("Run Paused")).child(form.clone()),
                    cx,
                ))
            }
        }
        body.when(!links.is_empty(), |d| d.child(h_flex().gap_2().flex_wrap().children(links)))
    }

    fn answers(&self, cx: &App) -> Div {
        use components::{Cell, Column, CompactTable, Notice, Row, Width};
        let history = self.history.read(cx);
        let mut rows = vec![];
        for v in history.value.iter().flatten() {
            let (Some(p), Some(a)) = (&v.prompt, &v.response) else { continue };
            if p.scope.as_ref().and_then(|s| s.execution_id.as_ref()).is_some_and(|id| Some(id) != self.selected.as_ref()) {
                continue;
            }
            let Some(def) = &p.definition else { continue };
            let action = def
                .actions
                .iter()
                .find(|b| b.identifier == a.action)
                .map_or(if a.accepted { "Submitted" } else { "Cancelled" }, |b| &b.label);
            let prompt = SharedString::from(format!("{} · {action}", prompts::title(def)));
            let fields: Vec<_> = def
                .fields
                .iter()
                .filter_map(|field| {
                    let m = field.metadata.as_ref()?;
                    let value = a.values.as_ref()?.values.get(&m.identifier)?;
                    Some((m.label.clone(), dokime_presentation::format::value(value, None)))
                })
                .collect();
            if fields.is_empty() {
                rows.push(Row {
                    cells: vec![Cell::Text(prompt.clone()), Cell::Text("".into()), Cell::Text("".into())],
                    open: None,
                });
            }
            for (i, (label, value)) in fields.into_iter().enumerate() {
                let first = if i == 0 { prompt.clone() } else { SharedString::default() };
                rows.push(Row {
                    cells: vec![Cell::Text(first), Cell::Text(label.into()), Cell::Text(value.into())],
                    open: None,
                });
            }
        }
        let body = if let Some(error) = &history.error {
            components::notice(Notice::Failed(message(error).into()), cx).into_any_element()
        } else if history.value.is_none() {
            components::notice(Notice::Loading, cx).into_any_element()
        } else if rows.is_empty() {
            components::notice(Notice::Empty("No Answers".into()), cx).into_any_element()
        } else {
            CompactTable {
                id: "prompt-history".into(),
                columns: vec![
                    Column {
                        label: "Prompt".into(),
                        width: Width::Part(0.36),
                    },
                    Column {
                        label: "Field".into(),
                        width: Width::Part(0.28),
                    },
                    Column {
                        label: "Answer".into(),
                        width: Width::Rest,
                    },
                ],
                rows,
            }
            .render(cx)
            .into_any_element()
        };
        components::Section {
            title: "Prompt History".into(),
            subtitle: "Responses recorded for this execution.".into(),
            actions: vec![],
            body,
        }
        .render(cx)
    }
}

fn move_rows<T>(rows: &mut [T], selected: impl Fn(&T) -> bool, down: bool) {
    for offset in 1..rows.len() {
        let (from, to) = if down { (rows.len() - 1 - offset, rows.len() - offset) } else { (offset, offset - 1) };
        if selected(&rows[from]) && !selected(&rows[to]) {
            rows.swap(from, to)
        }
    }
}

impl Render for Cycle {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.plan.read(cx);
        let Some(plan) = &state.value else {
            let (title, description) = if let Some(e) = &state.error {
                ("Cycle Unavailable", message(e))
            } else if self.session.read(cx).client.is_none() {
                ("Disconnected", "Connect to a backend to open this cycle.".into())
            } else {
                ("Loading Cycle", String::new())
            };
            return div()
                .id("cycle-state")
                .size_full()
                .aria_label(title)
                .child(components::empty_state(title, description))
                .test_support()
                .into_any_element();
        };
        let node = plan.rows.iter().find(|n| Some(n.key()) == self.selected.as_deref());
        let id = node.and_then(Node::id).map(str::to_owned);
        let title = if let Some(n) = node {
            self.progress.as_ref().and_then(|p| p.read(cx).label(cx)).unwrap_or(&n.title).to_owned()
        } else {
            plan.cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Cycle".into())
        };
        let status = model::cycle_label(&plan.cycle, !self.forms.is_empty());
        let sealed = node.map_or(plan.cycle.sealed, Node::sealed);
        let mut name = h_flex().gap_2().child(components::title(title.clone()).min_w_0().truncate());
        if node.is_none() || id.is_some() {
            let target = id.clone();
            let auto = plan.cycle.continue_automatically;
            name = name.child(
                Button::new("rename")
                    .min_h(crate::settings_page::control_height(cx))
                    .small()
                    .ghost()
                    .icon(IconName::Pencil)
                    .tooltip("Rename")
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.perform(Action::Settings(title.clone(), auto), "Rename", target.clone(), w, cx)
                    })),
            );
        }
        let mut header = v_flex().gap_1().child(name);
        header = if let Some(p) = &self.progress {
            header.child(p.clone())
        } else {
            header.child(div().text_sm().text_color(cx.theme().muted_foreground).child(
                node.map_or_else(|| format!("{status} · {}", model::cases(plan.cycle.case_count)), |n| n.status().label().to_owned()),
            ))
        };
        let mut actions = self.controls(plan, node, cx);
        for (label, key, icon, archive) in [
            ("Export Evidence", "Evidence.zip", IconName::FileArchive, true),
            (if id.is_some() { "Save Report" } else { "Download Report" }, "Report.html", IconName::Download, false),
        ] {
            let id = id.clone();
            actions = actions.child(
                Button::new(key)
                    .min_h(crate::settings_page::control_height(cx))
                    .icon(icon)
                    .label(label)
                    .disabled(self.busy.contains(key) || (!sealed && (archive || node.is_some())))
                    .on_click(cx.listener(move |this, _, _, cx| this.download(id.clone(), archive, cx))),
            );
        }
        if sealed && let Some(detail) = node.and_then(|n| n.execution.as_ref()) {
            let owner = cx.weak_entity();
            let id = id.unwrap();
            if self.table.is_some() {
                actions = actions.child(
                    Button::new("close-stream")
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(IconName::X)
                        .label("Close Stream")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.table = None;
                            cx.notify()
                        })),
                );
            }
            let streams: Vec<_> = detail.schemas.iter().flat_map(|s| &s.streams).cloned().collect();
            if !streams.is_empty() {
                actions = actions.child(
                    Button::new("streams")
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(IconName::ChartLine)
                        .label("Streams")
                        .dropdown_menu(move |mut menu, _, _| {
                            for (index, stream) in streams.iter().enumerate() {
                                let name = stream.metadata.as_ref().map_or("Telemetry", |m| m.label.as_str());
                                // Streams without a name are told apart by their position.
                                let label = match stream.metadata.as_ref() {
                                    Some(_) => name.to_owned(),
                                    None => format!("{name} {}", index + 1),
                                };
                                let schema = std::sync::Arc::new(stream.clone());
                                let owner = owner.clone();
                                let id = id.clone();
                                menu = menu.item(crate::components::menu_item(label).on_click(move |_, w, cx| {
                                    let _ = owner.update(cx, |this, cx| {
                                        let table = tables::open(&this.session, id.clone(), schema.clone(), w, cx);
                                        cx.observe(&table, |_, _, cx| cx.notify()).detach();
                                        this.table = Some(table);
                                        cx.notify()
                                    });
                                }));
                            }
                            menu
                        }),
                );
            }
        }
        actions = actions
            .child(
                Button::new("focus")
                    .min_h(crate::settings_page::control_height(cx))
                    .icon(if self.focus { IconName::Minimize2 } else { IconName::Maximize2 })
                    .tooltip(if self.focus { "Exit Focus Mode" } else { "Focus Mode" })
                    .on_click(cx.listener(|this, _, w, cx| this.perform(Action::Focus, "Focus Mode", None, w, cx))),
            )
            .child(self.menu(plan, node, cx));
        let mut content = v_flex().w_full().gap_5().child(header.child(actions.mt_2()));
        if let Some(error) = self.error.clone().or_else(|| state.error.as_ref().map(message)) {
            content = content.child(div().text_color(cx.theme().danger).child(error))
        }
        if !sealed {
            let line = if let Some(n) = node {
                if self
                    .pending
                    .read(cx)
                    .value
                    .iter()
                    .flatten()
                    .any(|v| v.prompt.as_ref().and_then(|p| p.scope.as_ref()).and_then(|s| s.execution_id.as_deref()) == Some(n.key()))
                {
                    "Waiting for your answer below.".into()
                } else if let Some(c) = self
                    .progress
                    .as_ref()
                    .and_then(|p| p.read(cx).execution(cx))
                    .or(n.execution.as_ref())
                    .and_then(|e| e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref()))
                    && (c.stop_requested || c.paused)
                {
                    if c.stop_requested { "Stopping and saving evidence.".into() } else { "Execution paused.".into() }
                } else {
                    match n.status() {
                        model::Status::Planned if n.execution.is_none() => "Create an execution to run this case.",
                        model::Status::Planned => "Not started. Select Start to run this execution.",
                        model::Status::Finalizing => "Finalizing and saving evidence.",
                        _ => "Execution in progress.",
                    }
                    .to_owned()
                }
            } else if let Some(n) = plan.rows.iter().find(|n| n.status() == model::Status::Running) {
                format!("Running · {}", n.title)
            } else {
                status.to_owned()
            };
            let mut control = v_flex().gap_3().child(line);
            if let Some(progress) = &self.progress {
                control = control.children(progress.read(cx).step(cx))
            }
            content = content.child(
                v_flex()
                    .gap_3()
                    .child(components::heading("Status".into(), "Progress of the Selected Case".into(), vec![], cx))
                    .child(components::card(control, cx)),
            );
        }
        if let Some((_, reason)) = node.and_then(|n| n.execution.as_ref()).and_then(|e| e.outcome.as_ref()).and_then(model::outcome)
            && !reason.is_empty()
        {
            content = content.child(reason.to_owned());
        }
        if !self.forms.is_empty() || self.pending.read(cx).error.is_some() {
            content = content.child(self.questions(plan, cx))
        }
        if self.history.read(cx).value.iter().flatten().any(|v| {
            v.response.is_some()
                && v.prompt.as_ref().and_then(|p| p.scope.as_ref()).and_then(|s| s.execution_id.as_ref()) == self.selected.as_ref()
        }) {
            content = content.child(self.answers(cx))
        }
        if let Some(table) = &self.table {
            content = content
                .children(table.read(cx).delegate().message.clone())
                .child(div().h(rems(28.)).child(components::table_panel(table, cx)));
        } else if let Some(e) = &self.evidence {
            content = content.child(e.clone())
        } else if plan.rows.is_empty() {
            content = content.child(
                div()
                    .id("cycle-state")
                    .aria_label("No Cases")
                    .child(components::empty_state("No Cases", "Add cases from the library."))
                    .test_support(),
            )
        }
        v_flex()
            .w_full()
            .min_h_0()
            .flex_1()
            .id(SharedString::from(format!("sections-{}", self.selected.as_ref().unwrap_or(&self.id))))
            .overflow_y_scroll()
            .child(content.flex_none().pb_6())
            .test_support()
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_latest_finished_case_can_run_again() {
        use super::{Node, api};
        let mut cycle = api::CycleSummary::default();
        let mut node = Node {
            case: Default::default(),
            execution: None,
            newest: true,
            ordinal: 1,
            title: String::new(),
        };
        assert!(node.can_create(&cycle));
        node.execution = Some(api::ExecutionDetail {
            summary: Some(api::ExecutionSummary {
                state: api::ExecutionState::Open as i32,
                ..Default::default()
            }),
            ..Default::default()
        });
        assert!(!node.can_create(&cycle));
        node.execution.as_mut().unwrap().summary.as_mut().unwrap().state = api::ExecutionState::Sealed as i32;
        assert!(node.can_create(&cycle));
        node.newest = false;
        assert!(!node.can_create(&cycle));
        node.newest = true;
        cycle.sealed = true;
        assert!(!node.can_create(&cycle));
    }
    #[test]
    fn grouped_moves_keep_order_at_boundaries() {
        let mut rows = [1, 2, 3, 4, 5];
        let selected = |n: &i32| matches!(n, 1 | 3 | 4);
        super::move_rows(&mut rows, selected, false);
        assert_eq!(rows, [1, 3, 4, 2, 5]);
        super::move_rows(&mut rows, selected, true);
        assert_eq!(rows, [2, 1, 3, 4, 5]);
    }
}
