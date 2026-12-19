// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod actions;
mod data;
mod download;
mod evidence;
mod notes;
mod progress;
#[path = "../prompts/mod.rs"]
mod prompts;

use crate::{
    client, components,
    connection::host,
    document::{Document, Source},
    route::Route,
    state::{Change, Projection, Session},
};
use component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    h_flex, v_flex,
};
use data::{Node, Plan};
use dokime_client_internal as api;
use dokime_presentation::cycle as model;
use evidence::Evidence;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::{HashMap, HashSet};
use tonic::Status;

pub struct Cycle {
    session: Entity<Session>,
    id: String,
    focus: bool,
    selected: Option<String>,
    marked: HashSet<String>,
    order: Vec<String>,
    follow: bool,
    plan: Entity<Projection<Plan>>,
    pending: Entity<Projection<Vec<api::PromptView>>>,
    history: Entity<Projection<Vec<api::PromptView>>>,
    forms: HashMap<String, Entity<prompts::Form>>,
    evidence: Option<Entity<Evidence>>,
    progress: Option<Entity<progress::Progress>>,
    labels: HashMap<String, String>,
    show_document: bool,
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
                    .unwrap_or_else(|| format!("{} Cases", plan.cycle.case_count));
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
            Projection::load(&session, &[Change::Runtime], move |h| prompts::load(h, id.clone(), pending), cx)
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
            progress: None,
            labels: HashMap::new(),
            show_document: false,
            busy: HashSet::new(),
            error: None,
        }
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
            && let Some(active) = plan.rows.iter().find(|n| n.status() == "Running")
        {
            self.selected = Some(active.key().into())
        }
        let node = self
            .selected
            .as_deref()
            .and_then(|key| plan.rows.iter().find(|r| r.key() == key || r.newest && r.case.case_id == key))
            .or_else(|| plan.rows.iter().find(|r| r.status() == "Running"))
            .or_else(|| plan.rows.first());
        if let Some(node) = node {
            self.selected = Some(node.key().into());
            if self.evidence.as_ref().is_none_or(|e| e.read(cx).key != node.key()) {
                let key = node.key().to_owned();
                let case = node.case.case_id.clone();
                let id = node.id().map(str::to_owned);
                self.progress = id.clone().map(|name| {
                    let view = cx.new(|cx| progress::Progress::new(&self.session, name.clone(), cx));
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
                self.evidence = Some(cx.new(|cx| Evidence::new(&self.session, self.id.clone(), key, case, id, w, cx)));
            }
        } else {
            self.evidence = None;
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
                        this.selected = Some(id)
                    }
                }
                Err(e) => this.error = Some(e.message().into()),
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
            self.order = p.rows.iter().map(|r| r.key().to_owned()).collect()
        });
        cx.notify()
    }
    fn tree(&self, count: usize, cx: &Context<Self>) -> impl IntoElement {
        uniform_list(
            "case-tree",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let plan = this.plan.read(cx).value.as_ref().unwrap();
                let rows = &plan.rows;
                range
                    .filter_map(|i| rows.get(i))
                    .map(|r| {
                        let key = r.key().to_owned();
                        let selected = this.marked.contains(&key) || this.selected.as_ref() == Some(&key);
                        h_flex()
                            .gap_1()
                            .id(SharedString::from(key.clone()))
                            .h(rems(3.5))
                            .items_center()
                            .px_3()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().muted))
                            .when(selected, |s| s.bg(cx.theme().accent))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(this.labels.get(&key).unwrap_or(&r.title).clone()))
                                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child(
                                        if let Some(summary) = r.execution.as_ref().and_then(|e| e.summary.as_ref()) {
                                            format!("Execution {} · {}", summary.ordinal, r.status())
                                        } else {
                                            r.status().to_owned()
                                        },
                                    )),
                            )
                            .child(this.menu(plan, Some(r), cx))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                let modifiers = w.modifiers();
                                this.follow = false;
                                if modifiers.shift
                                    && let Some(start) = this
                                        .selected
                                        .as_ref()
                                        .and_then(|k| this.plan.read(cx).value.as_ref()?.rows.iter().position(|r| r.key() == k))
                                {
                                    let rows = &this.plan.read(cx).value.as_ref().unwrap().rows;
                                    if let Some(end) = rows.iter().position(|r| r.key() == key) {
                                        this.marked = rows[start.min(end)..=start.max(end)].iter().map(|r| r.key().into()).collect();
                                    }
                                } else if modifiers.control || modifiers.platform {
                                    if this.marked.is_empty()
                                        && let Some(s) = &this.selected
                                    {
                                        this.marked.insert(s.clone());
                                    }
                                    if !this.marked.insert(key.clone()) {
                                        this.marked.remove(&key);
                                    }
                                } else {
                                    this.marked.clear()
                                }
                                this.selected = Some(key.clone());
                                this.sync(w, cx)
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .min_h_0()
    }

    fn controls(&self, node: &Node, cx: &Context<Self>) -> Div {
        let mut row = h_flex().gap_2();
        let Some(e) = self.progress.as_ref().and_then(|v| v.read(cx).execution(cx)).or(node.execution.as_ref()) else { return row };
        let Some(id) = node.id() else { return row };
        if let Some(c) = e.controls.as_ref().or_else(|| e.summary.as_ref()?.controls.as_ref())
            && !c.stop_requested
            && e.live_state() != api::LiveExecutionState::CleaningUp
        {
            for (label, available) in
                [("Start", c.can_start), ("Pause", c.can_pause && !c.paused), ("Resume", c.can_resume && c.paused), ("Stop", c.can_stop)]
            {
                if !available {
                    continue;
                }
                let id = id.to_owned();
                row = row.child(
                    Button::new(label)
                        .label(label)
                        .when(label == "Start", |b| b.primary())
                        .when(label == "Stop", |b| b.danger())
                        .disabled(self.busy.contains(&id) || self.session.read(cx).stale)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let name = id.clone();
                            this.command(
                                name.clone(),
                                move |h| async move {
                                    let context = data::options(&h)?;
                                    let executions = &h.client().executions;
                                    match label {
                                        "Start" => {
                                            executions
                                                .start_with(
                                                    name,
                                                    api::ExecutionMode::Automatic,
                                                    api::ExecutionsStartOptions { context, ..Default::default() },
                                                )
                                                .await?;
                                        }
                                        "Stop" => {
                                            executions
                                                .stop_with(name, api::ExecutionsStopOptions { context, ..Default::default() })
                                                .await?;
                                        }
                                        _ => {
                                            let current = executions
                                                .get_with(
                                                    &name,
                                                    api::ExecutionsGetOptions {
                                                        context: context.clone(),
                                                        ..Default::default()
                                                    },
                                                )
                                                .await?;
                                            let mut value = current.value.ok_or_else(|| Status::not_found("Execution unavailable"))?;
                                            value.paused = label == "Pause";
                                            executions
                                                .set_with(
                                                    name,
                                                    value,
                                                    current.revision,
                                                    api::ExecutionsSetOptions { context, ..Default::default() },
                                                )
                                                .await?;
                                        }
                                    }
                                    Ok(None)
                                },
                                cx,
                            )
                        })),
                );
            }
        }
        row
    }

    fn questions(&self, plan: &Plan, cx: &Context<Self>) -> Div {
        let mut body = v_flex().gap_3();
        let pending = self.pending.read(cx);
        if let Some(error) = &pending.error {
            body = body.child(div().text_color(cx.theme().danger).child(error.message().to_owned()))
        }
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
                    body = body.child(
                        Button::new(SharedString::from(p.prompt_id.clone())).small().label(format!("Input Needed · {label}")).on_click(
                            cx.listener(move |this, _, w, cx| {
                                this.selected = Some(id.clone());
                                this.follow = false;
                                this.sync(w, cx)
                            }),
                        ),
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
                    v_flex().gap_2().child(div().text_color(tone).text_sm().child("Input Needed")).child(form.clone()),
                    cx,
                ))
            }
        }
        body
    }

    fn answers(&self, cx: &App) -> Div {
        let mut body = v_flex().gap_3();
        let mut count = 0;
        let history = self.history.read(cx);
        if let Some(error) = &history.error {
            body = body.child(div().text_color(cx.theme().danger).child(error.message().to_owned()))
        }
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
            count += 1;
            body = body.child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} · {action}", prompts::title(def))));
            for field in &def.fields {
                if let Some(m) = &field.metadata
                    && let Some(value) = a.values.as_ref().and_then(|v| v.values.get(&m.identifier))
                {
                    body = body.child(format!("{}  {}", m.label, dokime_presentation::format::value(value, None)))
                }
            }
        }
        if count == 0 && history.error.is_none() {
            body = body.child(if history.value.is_some() { "No Answers" } else { "Loading…" })
        }
        components::Section {
            title: "Prompt History".into(),
            subtitle: "Responses recorded for this execution.".into(),
            actions: vec![],
            body: components::card(body, cx).into_any_element(),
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.plan.read(cx);
        let Some(plan) = &state.value else {
            let (title, description) = if let Some(e) = &state.error {
                ("Cycle Unavailable", e.message().to_owned())
            } else if self.session.read(cx).client.is_none() {
                ("Disconnected", "Connect to a backend to open this cycle.".into())
            } else {
                ("Loading Cycle", String::new())
            };
            return components::empty_state(title, description).into_any_element();
        };
        let title = plan.cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Cycle".into());
        let status = model::cycle_label(&plan.cycle, !self.forms.is_empty());
        let mut content = v_flex().gap_5().p_5();

        let narrow = window.viewport_size().width < window.rem_size() * 68.;
        let mut header = h_flex().gap_2().px_4().py_3().when(narrow, |row| row.flex_wrap());
        if let Some(n) = plan.rows.iter().find(|r| Some(r.key()) == self.selected.as_deref()) {
            let title = self.progress.as_ref().and_then(|v| v.read(cx).label(cx)).unwrap_or(&n.title).to_owned();
            if let Some((_, reason)) = n.execution.as_ref().and_then(|e| e.outcome.as_ref()).and_then(model::outcome)
                && !reason.is_empty()
            {
                content = content.child(reason.to_owned())
            }
            let mut name = v_flex()
                .min_w_0()
                .when(narrow, |v| v.w_full().flex_none())
                .when(!narrow, |v| v.flex_1())
                .gap_1()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).truncate().child(title));
            name = if let Some(p) = &self.progress { name.child(p.clone()) } else { name.child(n.status()) };
            header = header.child(name).child(self.controls(n, cx));
        } else {
            content = content.child(components::empty_state("No Cases", "Add cases from the library."))
        }
        let mut document = None;
        if let Some(e) = &self.evidence {
            if let Some(view) = &e.read(cx).document {
                header =
                    header.child(Button::new("document").small().label(if self.show_document { "Sections" } else { "Document" }).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.show_document = !this.show_document;
                            cx.notify()
                        }),
                    ));
                if self.show_document {
                    document = Some(view.clone())
                }
            }
            if document.is_none() {
                content = content.child(e.clone()).child(self.answers(cx))
            }
        }
        if self.focus {
            header = header.child(self.menu(plan, None, cx))
        }
        if self.busy.contains("report") {
            content = content.child("Downloading Report…")
        }
        let mut main = v_flex().flex_1().min_w_0().child(header);
        if !self.forms.is_empty() || self.pending.read(cx).error.is_some() {
            main = main.child(
                v_flex()
                    .id("prompt-queue")
                    .max_h(relative(0.5))
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().px_5().py_2().child(self.questions(plan, cx))),
            )
        }
        if let Some(error) = self.error.clone().or_else(|| state.error.as_ref().map(|e| e.message().into())) {
            main = main.child(div().px_5().text_color(cx.theme().danger).child(error))
        }
        let scroll = v_flex().id("sections").min_h_0().overflow_y_scroll().child(content);
        main = if let Some(doc) = document { main.child(div().flex_1().min_h_0().child(doc)) } else { main.child(scroll.flex_1()) };
        let count = plan.rows.len();
        h_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .items_stretch()
            .when(!self.focus, |row| {
                row.child(
                    v_flex()
                        .w(rems(if narrow { 12. } else { 16. }))
                        .flex_none()
                        .bg(cx.theme().sidebar)
                        .child(
                            v_flex()
                                .p_3()
                                .child(h_flex().child(div().flex_1().min_w_0().truncate().child(title)).child(self.menu(plan, None, cx)))
                                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(status)),
                        )
                        .child(self.tree(count, cx)),
                )
            })
            .child(main)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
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
