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
    route::Route,
    state::{Change, Projection, Session},
};
use actions::Action;
use component::scroll::ScrollableElement as _;
use component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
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

pub struct Cycle {
    session: Entity<Session>,
    id: String,
    pub(crate) selected: Option<String>,
    pub(crate) marked: HashSet<String>,
    pub(crate) plan: Entity<Projection<Plan>>,
    pending: Entity<Projection<Vec<api::PromptView>>>,
    history: Entity<Projection<Vec<api::PromptView>>>,
    forms: HashMap<String, Entity<prompts::Form>>,
    evidence: Option<Entity<Evidence>>,
    overview: Option<Entity<crate::document::Document>>,
    progress: Option<Entity<progress::Progress>>,
    pub(crate) labels: HashMap<String, String>,
    busy: HashSet<String>,
    error: Option<String>,
}

impl Cycle {
    pub fn new(session: Entity<Session>, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Route::Cycle { cycle, case, execution, .. } = route else { unreachable!() };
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
                this.overview = None;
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
            selected: execution.or(case),
            marked: HashSet::new(),
            plan,
            pending,
            history,
            forms: HashMap::new(),
            evidence: None,
            overview: None,
            progress: None,
            labels: HashMap::new(),
            busy: HashSet::new(),
            error: None,
        }
    }

    pub(crate) fn select(&mut self, key: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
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
        self.perform(Action::New(case), "Re-Run", None, w, cx)
    }

    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.plan.read(cx).value.as_ref() else {
            cx.notify();
            return;
        };
        let node = self.selected.as_deref().and_then(|key| plan.rows.iter().find(|r| r.key() == key));
        // A case that has run opens its own view: its parameters and its executions.
        let case = node.is_none().then(|| case_runs(plan, self.selected.as_deref()).first().map(|n| n.case.clone())).flatten();
        // Nothing in an ended execution or a sealed cycle is editable, notes included.
        let ended = node.is_some_and(|n| n.sealed()) || plan.cycle.sealed;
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
                self.evidence = Some(cx.new(|cx| Evidence::new(&self.session, self.id.clone(), case, id, w, cx)));
            }
        } else if let Some(case) = case {
            self.progress = None;
            if self.evidence.as_ref().is_none_or(|e| e.read(cx).key != case.case_id) {
                self.evidence = Some(cx.new(|cx| Evidence::new(&self.session, self.id.clone(), case, None, w, cx)));
            }
        } else {
            self.evidence = None;
            self.progress = None;
        }
        if self.selected.is_some() {
            self.overview = None;
        } else if self.overview.is_none() {
            let scope = api::DocumentScope {
                cycle_id: self.id.clone(),
                ..Default::default()
            };
            self.overview = Some(cx.new(|cx| crate::document::Document::new(self.session.clone(), scope, w, cx)));
        }
        if let Some(notes) = self.evidence.as_ref().and_then(|e| e.read(cx).notes.clone()) {
            notes.update(cx, |notes, cx| notes.set_read_only(ended, cx));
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
                    }
                }
                Err(e) => this.error = Some(crate::client::reason(&e).to_owned()),
            }
            this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
            cx.notify()
        })
        .detach();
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
                    .icon(IconName::RotateCw)
                    .label("Re-Run")
                    .primary()
                    .disabled(stale || self.busy.contains(&case))
                    .on_click(cx.listener(move |this, _, w, cx| this.perform(Action::New(case.clone()), "Re-Run", None, w, cx))),
            );
        }
        let Some(e) = self.progress.as_ref().and_then(|p| p.read(cx).execution(cx)).or(n.execution.as_ref()) else { return row };
        let Some(c) = e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref()) else { return row };
        if c.stop_requested || e.live_state() == api::LiveExecutionState::CleaningUp {
            return row;
        }
        for (verb, label, icon, enabled) in [
            ("Start", "Start", IconName::Play, c.can_start),
            ("Pause", "Pause", IconName::Pause, c.can_pause && !c.paused),
            ("Resume", "Resume", IconName::Play, c.can_resume && c.paused),
            ("Stop", "Stop", IconName::Square, c.can_stop),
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
            body = body.child(div().text_color(cx.theme().danger).child(crate::client::reason(error).to_owned()))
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
                // An accent rule marks the paused prompt without boxing its inputs in a second frame.
                body = body.child(
                    v_flex()
                        .gap_2()
                        .pl_3()
                        .border_l_2()
                        .border_color(tone)
                        .child(div().text_color(tone).text_sm().child("Run Paused"))
                        .child(form.clone()),
                )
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
            components::notice_card(Notice::Failed(crate::client::reason(error).to_owned().into()), cx).into_any_element()
        } else if history.value.is_none() {
            components::notice_card(Notice::Loading, cx).into_any_element()
        } else if rows.is_empty() {
            components::notice_card(Notice::Empty("No Answers".into()), cx).into_any_element()
        } else {
            CompactTable {
                id: "prompt-history".into(),
                selected: None,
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

impl Render for Cycle {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.plan.read(cx);
        let Some(plan) = &state.value else {
            let (title, description) = if let Some(e) = &state.error {
                ("Cycle Unavailable", crate::client::reason(e).to_owned())
            } else if self.session.read(cx).client.is_none() {
                ("Disconnected", "Connect to a backend to open this cycle.".into())
            } else {
                ("Loading Cycle", String::new())
            };
            return div()
                .id("cycle-state")
                .size_full()
                .aria_label(title)
                .child(components::empty_state(title, description, cx))
                .test_support()
                .into_any_element();
        };
        let node = plan.rows.iter().find(|n| Some(n.key()) == self.selected.as_deref());
        let runs = if node.is_none() { case_runs(plan, self.selected.as_deref()) } else { vec![] };
        if !runs.is_empty() {
            let content = self.case_view(plan, &runs, cx);
            return self.page(content);
        }
        if self.selected.is_some() && node.is_none() {
            let notice = if state.loading() {
                components::Notice::Loading
            } else {
                components::Notice::Failed("Selection unavailable. Select another case or execution.".into())
            };
            return self.page(components::notice_card(notice, cx));
        }
        let id = node.and_then(Node::id).map(str::to_owned);
        let title = if let Some(n) = node {
            self.progress.as_ref().and_then(|p| p.read(cx).label(cx)).unwrap_or(&n.title).to_owned()
        } else {
            plan.cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Cycle".into())
        };
        let status = model::cycle_label(&plan.cycle, !self.forms.is_empty());
        let sealed = node.map_or(plan.cycle.sealed, Node::sealed);
        let mut name = h_flex().gap_2().child(components::title(title.clone(), cx).min_w_0().truncate());
        if (node.is_none() || id.is_some()) && !sealed {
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
        // The title leads; status, runtime and the menu sit together at the row's right end.
        let state_row = if let Some(p) = &self.progress {
            h_flex().child(p.clone())
        } else if let Some(n) = node {
            h_flex().child(components::status_pill(n.status(), cx))
        } else {
            let tone = if plan.cycle.running_count > 0 { model::Tone::Active } else { model::Tone::Neutral };
            h_flex()
                .gap_2()
                .child(components::tone_pill(status, tone, cx))
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(model::cases(plan.cycle.case_count)))
        };
        let state_row = state_row.gap_2().items_center().ml_auto().child(self.menu(plan, node, cx));
        let title_row = h_flex().w_full().gap_2().items_center().flex_wrap().child(name.min_w_0()).child(state_row);
        // One muted line says what is happening now, or why the run ended.
        let subtitle: Option<String> = if !sealed {
            Some(if let Some(n) = node {
                if self
                    .pending
                    .read(cx)
                    .value
                    .iter()
                    .flatten()
                    .any(|v| v.prompt.as_ref().and_then(|p| p.scope.as_ref()).and_then(|s| s.execution_id.as_deref()) == Some(n.key()))
                {
                    "Waiting for Your Answer Below".into()
                } else if let Some(c) = self
                    .progress
                    .as_ref()
                    .and_then(|p| p.read(cx).execution(cx))
                    .or(n.execution.as_ref())
                    .and_then(|e| e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref()))
                    && (c.stop_requested || c.paused)
                {
                    if c.stop_requested { "Stopping and Saving Evidence".into() } else { "Paused".into() }
                } else if let Some(step) = self.progress.as_ref().and_then(|p| p.read(cx).step_label(cx)) {
                    step
                } else {
                    match n.status() {
                        model::Status::Planned if n.execution.is_none() => "Create an execution to run this case.",
                        model::Status::Planned => "Not started. Select Start to run this execution.",
                        model::Status::Finalizing => "Finalizing and Saving Evidence",
                        _ => "Running",
                    }
                    .to_owned()
                }
            } else if let Some(n) = plan.rows.iter().find(|n| n.status() == model::Status::Running) {
                format!("Running · {}", n.title)
            } else {
                status.to_owned()
            })
        } else {
            node.and_then(|n| n.execution.as_ref())
                .and_then(|e| e.outcome.as_ref())
                .and_then(model::outcome)
                .map(|(_, reason)| reason.to_owned())
                .filter(|r| !r.is_empty())
        };
        // One action row: progress with the live controls while running, the outputs once ended.
        let mut actions = self.controls(plan, node, cx);
        // A cycle's report needs every execution ended; offer it once they have, rather than
        // letting the click fail.
        let ongoing = node.is_none() && plan.rows.iter().any(|n| n.status().active());
        // An ended execution's evidence seals moments later; its outputs wait for that.
        let saving = node.is_some_and(|n| n.sealed() && !n.evidence_sealed());
        if sealed || node.is_none() {
            for (label, key, icon, archive) in [
                (if id.is_some() { "Save Report" } else { "Download Report" }, "Report.html", IconName::Download, false),
                ("Export Evidence", "Evidence.zip", IconName::FileArchive, true),
            ] {
                let id = id.clone();
                actions = actions.child(
                    Button::new(key)
                        .min_h(crate::settings_page::control_height(cx))
                        .icon(icon)
                        .label(label)
                        .disabled(self.busy.contains(key) || ongoing || saving || (!sealed && (archive || node.is_some())))
                        .when(ongoing, |b| b.tooltip("Available once all executions have ended"))
                        .when(saving, |b| b.tooltip("Available once its evidence is sealed"))
                        .on_click(cx.listener(move |this, _, _, cx| this.download(id.clone(), archive, cx))),
                );
            }
        }
        let bar = if sealed { None } else { self.progress.as_ref().and_then(|p| p.read(cx).bar(cx)) };
        let action_row = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .flex_wrap()
            .children(bar.map(|b| b.flex_1().min_w(rems(12.))))
            .child(actions.when(!sealed && node.is_some(), |a| a.ml_auto()));
        let header = v_flex()
            .gap_1()
            .child(title_row)
            .children(subtitle.map(|s| div().text_color(cx.theme().muted_foreground).child(s)))
            .child(action_row.mt_3());
        let mut content = v_flex().w_full().gap_5().child(header);
        if let Some(error) = self.error.clone().or_else(|| state.error.as_ref().map(|error| crate::client::reason(error).to_owned())) {
            content = content.child(components::notice_card(components::Notice::Failed(error.into()), cx))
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
        if let Some(e) = &self.evidence {
            content = content.child(e.clone())
        } else if plan.rows.is_empty() {
            content = content.child(
                div()
                    .id("cycle-state")
                    .aria_label("No Cases")
                    .child(components::empty_state("No Cases", "Add cases from the library.", cx))
                    .test_support(),
            )
        }
        self.page(content.children(self.overview.clone()))
    }
}

impl Cycle {
    /// The page's one scrolling column.
    fn page(&self, content: Div) -> AnyElement {
        let column = v_flex()
            .size_full()
            .id("sections")
            .child(content.flex_none().pb_6())
            .test_support()
            .p(components::FOCUS_ROOM)
            // A gutter for the scrollbar, so cards and row actions never sit under it.
            .pr(components::SCROLL_GUTTER + components::FOCUS_ROOM)
            .overflow_y_scrollbar()
            // Executions do not share one scroll position.
            .id(SharedString::from(format!("sections-{}", self.selected.as_ref().unwrap_or(&self.id))));
        v_flex().flex_1().min_h_0().m(-components::FOCUS_ROOM).child(column).into_any_element()
    }

    /// A case that has run: its name and latest status, Re-Run, its executions (a row opens
    /// one), then the case's parameters.
    fn case_view(&self, plan: &Plan, runs: &[&Node], cx: &Context<Self>) -> Div {
        use components::{Cell, Column, CompactTable, Row, Width};
        let first = runs[0];
        let newest = runs.iter().copied().find(|n| n.newest).unwrap_or(runs[runs.len() - 1]);
        let title_row = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(components::title(first.title.clone(), cx).min_w_0().truncate())
            .child(h_flex().ml_auto().child(components::status_pill(newest.status(), cx)));
        let mut header = v_flex().gap_1().child(title_row).child(div().text_color(cx.theme().muted_foreground).child(match runs.len() {
            1 => "1 Execution".to_owned(),
            n => format!("{n} Executions"),
        }));
        if runs.iter().any(|n| n.can_create(&plan.cycle)) {
            let case = first.case.case_id.clone();
            let stale = self.session.read(cx).stale;
            header = header.child(
                h_flex().mt_3().child(
                    Button::new("new")
                        .min_h(crate::settings_page::control_height(cx))
                        .w(rems(12.))
                        .icon(IconName::RotateCw)
                        .label("Re-Run")
                        .primary()
                        .disabled(stale || self.busy.contains(&case))
                        .on_click(cx.listener(move |this, _, w, cx| this.perform(Action::New(case.clone()), "Re-Run", None, w, cx))),
                ),
            );
        }
        let now = std::time::SystemTime::now().into();
        let rows = runs
            .iter()
            .map(|n| {
                let e = n.execution.as_ref();
                let started = e.and_then(|e| e.started_at.as_ref()).map(|t| started(t.seconds)).unwrap_or_default();
                let elapsed = e.map(|e| dokime_presentation::cycle::progress(e, &[], Some(&now))).unwrap_or_default();
                let route = crate::route::Route::Cycle {
                    cycle: self.id.clone(),
                    case: Some(n.case.case_id.clone()),
                    execution: n.id().map(str::to_owned),
                    focus: false,
                };
                let session = self.session.clone();
                Row {
                    cells: vec![
                        Cell::Text(format!("Execution {}", n.ordinal).into()),
                        Cell::Element(components::status_pill(n.status(), cx).into_any_element()),
                        Cell::Mono(elapsed.into()),
                        Cell::Mono(started.into()),
                    ],
                    open: Some(std::rc::Rc::new(move |_, cx| session.update(cx, |_, cx| cx.emit(route.clone())))),
                }
            })
            .collect();
        let table = CompactTable {
            id: "case-executions".into(),
            selected: None,
            columns: vec![
                Column {
                    label: "Execution".into(),
                    width: Width::Rest,
                },
                Column {
                    label: "Status".into(),
                    width: Width::Rems(8.),
                },
                Column {
                    label: "Duration".into(),
                    width: Width::Rems(8.),
                },
                Column {
                    label: "Started".into(),
                    width: Width::Rems(10.),
                },
            ],
            rows,
        }
        .render(cx)
        .test_support();
        let executions = components::Section {
            title: "Executions".into(),
            subtitle: "Every run of this case. Open one to see its document.".into(),
            actions: vec![],
            body: table.into_any_element(),
        }
        .render(cx);
        let mut content = v_flex().w_full().gap_5().child(header).child(executions);
        if let Some(error) = self.error.clone() {
            content = content.child(components::notice_card(components::Notice::Failed(error.into()), cx))
        }
        content.children(self.evidence.clone())
    }
}

/// The case's executions, oldest first, when the selection names a case that has run.
fn case_runs<'a>(plan: &'a Plan, key: Option<&str>) -> Vec<&'a Node> {
    let Some(key) = key else { return vec![] };
    plan.rows.iter().filter(|r| r.case.case_id == key && r.execution.is_some()).collect()
}

/// When an execution started, in local time; the date only once it is not today.
fn started(seconds: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(time) = Local.timestamp_opt(seconds, 0).single() else { return String::new() };
    time.format(if time.date_naive() == Local::now().date_naive() { "%H:%M:%S" } else { "%Y-%m-%d %H:%M" }).to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_finished_execution_can_run_again() {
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
        assert!(node.can_create(&cycle));
        cycle.sealed = true;
        assert!(!node.can_create(&cycle));
    }
}
