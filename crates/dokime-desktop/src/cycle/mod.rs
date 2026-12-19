// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod data;
mod evidence;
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
        cx.observe_in(&plan, window, |this, _, w, cx| this.sync(w, cx)).detach();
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

    fn tree(&self, count: usize, cx: &mut Context<Self>) -> impl IntoElement {
        uniform_list(
            "case-tree",
            count,
            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                let rows = this.plan.read(cx).value.as_ref().map_or(&[][..], |p| p.rows.as_slice());
                range
                    .filter_map(|i| rows.get(i))
                    .map(|r| {
                        let key = r.key().to_owned();
                        let selected = this.selected.as_ref() == Some(&key);
                        v_flex()
                            .id(SharedString::from(key.clone()))
                            .h(rems(3.5))
                            .justify_center()
                            .px_3()
                            .cursor_pointer()
                            .hover(|s| s.bg(cx.theme().muted))
                            .when(selected, |s| s.bg(cx.theme().accent))
                            .child(div().truncate().child(this.labels.get(&key).unwrap_or(&r.title).clone()))
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(r.status()))
                            .on_click(cx.listener(move |this, _, w, cx| {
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

    fn questions(&self, cx: &Context<Self>) -> Div {
        let mut body = v_flex().gap_3();
        let pending = self.pending.read(cx);
        if let Some(error) = &pending.error {
            body = body.child(div().text_color(cx.theme().danger).child(error.message().to_owned()))
        }
        for p in pending.value.iter().flatten().filter_map(|v| v.prompt.as_ref()) {
            if let Some(form) = self.forms.get(&p.prompt_id) {
                body = body.child(components::card(form.clone(), cx))
            }
        }
        body
    }

    fn answers(&self, cx: &App) -> Div {
        let mut body = v_flex().gap_3();
        for v in self.history.read(cx).value.iter().flatten() {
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
            body = body.child(format!("{} · {action}", prompts::title(def)));
            for field in &def.fields {
                if let Some(m) = &field.metadata
                    && let Some(value) = a.values.as_ref().and_then(|v| v.values.get(&m.identifier))
                {
                    body = body.child(format!("{}  {}", m.label, dokime_presentation::format::value(value, None)))
                }
            }
        }
        body
    }
}

impl Render for Cycle {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        if !self.forms.is_empty() || self.pending.read(cx).error.is_some() {
            content = content.child(self.questions(cx))
        }
        let mut header = h_flex().gap_2().px_5().py_3();
        if let Some(n) = plan.rows.iter().find(|r| Some(r.key()) == self.selected.as_deref()) {
            let title = self.progress.as_ref().and_then(|v| v.read(cx).label(cx)).unwrap_or(&n.title).to_owned();
            if let Some((_, reason)) = n.execution.as_ref().and_then(|e| e.outcome.as_ref()).and_then(model::outcome)
                && !reason.is_empty()
            {
                content = content.child(reason.to_owned())
            }
            let mut name =
                v_flex().min_w_0().flex_1().gap_1().child(div().text_xl().font_weight(FontWeight::SEMIBOLD).truncate().child(title));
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
        let mut main = v_flex().flex_1().min_w_0().child(header);
        if let Some(error) = self.error.clone().or_else(|| state.error.as_ref().map(|e| e.message().into())) {
            main = main.child(div().px_5().text_color(cx.theme().danger).child(error))
        }
        let scroll = v_flex().id("sections").min_h_0().overflow_y_scroll().child(content);
        main = if let Some(doc) = document {
            main.child(scroll.max_h(rems(16.))).child(div().flex_1().min_h_0().child(doc))
        } else {
            main.child(scroll.flex_1())
        };
        let count = plan.rows.len();
        h_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .items_stretch()
            .when(!self.focus, |row| {
                row.child(
                    v_flex()
                        .w(rems(16.))
                        .bg(cx.theme().sidebar)
                        .child(
                            v_flex()
                                .p_3()
                                .child(div().truncate().child(title))
                                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(status)),
                        )
                        .child(self.tree(count, cx)),
                )
            })
            .child(main)
            .into_any_element()
    }
}
