// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod answer;

use super::*;
use answer::{kind, parse, text};
use component::{
    Selectable,
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
};
use dokime_sdk::{MapValue, Prompt, PromptAction, PromptActionEmphasis as Emphasis, PromptFieldKind as Field, value::Kind};

pub(crate) async fn load(host: host::Session, id: Option<String>, pending: bool) -> Result<Vec<api::PromptView>, Status> {
    let mut query = api::PromptsListOptions {
        cycle_id: id,
        context: data::options(&host)?,
        ..Default::default()
    };
    let mut views = vec![];
    loop {
        let page = host.client().prompts.list_with("", pending, query.clone()).await?;
        views.extend(page.prompts);
        if page.next_page_token.is_empty() {
            views.sort_by(|a, b| {
                let key = |v: &api::PromptView| {
                    let at = if pending {
                        v.prompt.as_ref().and_then(|p| p.created_at)
                    } else {
                        v.response.as_ref().and_then(|r| r.submitted_at)
                    };
                    at.map(|t| (t.seconds, t.nanos)).unwrap_or((i64::MAX, 0))
                };
                key(a).cmp(&key(b)).then_with(|| a.prompt.as_ref().map(|p| &p.prompt_id).cmp(&b.prompt.as_ref().map(|p| &p.prompt_id)))
            });
            return Ok(views);
        }
        if query.page.as_ref().is_some_and(|p| p.page_token == page.next_page_token) {
            return Err(Status::data_loss("Repeated prompt page"));
        }
        query.at = page.resolved_at;
        query.page = Some(api::PageRequest {
            page_token: page.next_page_token,
            ..Default::default()
        });
    }
}

pub(super) fn title(p: &Prompt) -> String {
    p.metadata.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Operator Input".into())
}

pub(super) struct Form {
    session: Entity<Session>,
    id: String,
    prompt: Prompt,
    fields: Vec<Vec<Entity<InputState>>>,
    sending: bool,
    error: Option<String>,
}

impl Form {
    pub fn new(session: Entity<Session>, id: String, mut prompt: Prompt, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if prompt.actions.is_empty() {
            prompt.actions.push(PromptAction {
                identifier: "submit".into(),
                label: "Submit".into(),
                emphasis: Emphasis::Primary as i32,
                ..Default::default()
            });
        }
        let fields = prompt
            .fields
            .iter()
            .map(|field| {
                let defaults = match field.default_value.as_ref() {
                    Some(v) => match &v.kind {
                        Some(Kind::List(l)) => l.values.iter().map(text).collect(),
                        _ => vec![text(v)],
                    },
                    None if kind(field) == Field::Boolean && !field.multiple => vec!["false".into()],
                    None if field.multiple && (!field.required || kind(field) == Field::Choice) => vec![],
                    None => vec![String::new()],
                };
                defaults.into_iter().map(|v| Self::input(v, window, cx)).collect()
            })
            .collect();
        Self {
            session,
            id,
            prompt,
            fields,
            sending: false,
            error: None,
        }
    }

    fn input(value: String, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        input
    }

    fn items(&self, i: usize, cx: &App) -> Vec<String> {
        self.fields[i].iter().map(|v| v.read(cx).value().to_string()).collect()
    }

    fn submit(&mut self, action: String, decision: Option<(usize, bool)>, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let accepted = !dokime_presentation::cycle::withdraws(&action);
        let mut answers = MapValue::default();
        if accepted {
            for (i, f) in self.prompt.fields.iter().enumerate() {
                let items = decision.filter(|(ix, _)| *ix == i).map_or_else(|| self.items(i, cx), |(_, b)| vec![b.to_string()]);
                match parse(f, items) {
                    Ok(Some(v)) => {
                        if let Some(m) = &f.metadata {
                            answers.values.insert(m.identifier.clone(), v);
                        }
                    }
                    Ok(None) => (),
                    Err(e) => {
                        self.error = Some(e);
                        cx.notify();
                        return;
                    }
                }
            }
        }
        self.sending = true;
        self.error = None;
        cx.notify();
        let id = self.id.clone();
        client::unary(
            cx,
            async move {
                host.client()
                    .prompts
                    .answers
                    .create_with(
                        id,
                        action,
                        answers,
                        accepted,
                        api::PromptsAnswersCreateOptions {
                            context: data::options(&host)?,
                            ..Default::default()
                        },
                    )
                    .await
            },
            |this, r, cx| {
                match r {
                    Err(e) => {
                        this.sending = false;
                        this.error = Some(crate::client::reason(&e).to_owned())
                    }
                    Ok(_) => this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx)),
                }
                cx.notify()
            },
        )
        .detach()
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = title(&self.prompt);
        let detail = self.prompt.message.trim();
        let mut body = v_flex()
            .gap_3()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(heading.clone()))
            .when(!detail.is_empty() && detail != heading.trim(), |b| b.child(detail.to_owned()));
        let mut booleans = self.prompt.fields.iter().enumerate().filter(|(_, f)| kind(f) == Field::Boolean && !f.multiple);
        let decision = booleans.next().map(|(i, _)| i).filter(|_| {
            booleans.next().is_none()
                && self.prompt.actions.iter().filter(|a| !dokime_presentation::cycle::withdraws(&a.identifier)).count() == 1
        });
        let mut invalid = false;
        for (i, f) in self.prompt.fields.iter().enumerate() {
            let Some(m) = &f.metadata else { continue };
            let key = &m.identifier;
            let items = self.items(i, cx);
            if m.label.trim() != heading.trim() && m.label.trim() != detail {
                body = body.child(div().text_sm().child(if m.label.is_empty() { "Value".to_owned() } else { m.label.clone() }));
            }
            if Some(i) == decision {
                continue;
            }
            if kind(f) == Field::Choice {
                let mut choices = h_flex().flex_wrap().gap_1();
                for choice in &f.choices {
                    let value = text(choice);
                    let multiple = f.multiple;
                    let selected = items.iter().position(|v| v == &value);
                    choices = choices.child(
                        Button::new(SharedString::from(format!("{key}-{value}")))
                            .min_h(crate::settings_page::control_height(cx))
                            .small()
                            .label(value.clone())
                            .selected(selected.is_some())
                            .on_click(cx.listener(move |this, _, w, cx| {
                                if !multiple {
                                    this.fields[i].clear()
                                }
                                if let Some(j) = selected.filter(|_| multiple) {
                                    this.fields[i].remove(j);
                                } else {
                                    this.fields[i].push(Self::input(value.clone(), w, cx))
                                }
                                cx.notify();
                            })),
                    );
                }
                body = body.child(choices);
            } else {
                for (j, input) in self.fields[i].iter().enumerate() {
                    let mut row = h_flex().gap_2();
                    if kind(f) == Field::Boolean {
                        row = row.child(
                            Checkbox::new(("boolean", input.entity_id()))
                                .checked(items[j] == "true")
                                .label(if items[j] == "true" { "Yes" } else { "No" })
                                .on_click(cx.listener(move |this, b: &bool, w, cx| {
                                    this.fields[i][j] = Self::input(b.to_string(), w, cx);
                                    cx.notify()
                                })),
                        );
                    } else {
                        row = row.child(Input::new(input).min_h(crate::settings_page::control_height(cx)).small())
                    }
                    if f.multiple {
                        row = row.child(
                            Button::new(("remove", input.entity_id()))
                                .min_h(crate::settings_page::control_height(cx))
                                .ghost()
                                .small()
                                .label("Remove")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.fields[i].remove(j);
                                    cx.notify()
                                })),
                        );
                    }
                    body = body.child(row)
                }
                if f.multiple {
                    body = body.child(
                        Button::new(SharedString::from(format!("add-{key}")))
                            .min_h(crate::settings_page::control_height(cx))
                            .small()
                            .label("Add Value")
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.fields[i].push(Self::input(String::new(), w, cx));
                                cx.notify()
                            })),
                    );
                }
            }
            if let Err(error) = parse(f, items) {
                invalid = true;
                body = body.child(div().text_sm().text_color(cx.theme().danger).child(error))
            }
        }
        let mut actions = h_flex().flex_wrap().justify_end().gap_2().border_t_1().border_color(cx.theme().border).pt_3();
        for a in &self.prompt.actions {
            let id = a.identifier.clone();
            if let Some(i) = decision
                && !dokime_presentation::cycle::withdraws(&id)
            {
                for (b, label) in [(false, "No"), (true, "Yes")] {
                    let action = id.clone();
                    actions = actions.child(
                        Button::new(label)
                            .min_h(crate::settings_page::control_height(cx))
                            .label(label)
                            .when(b, |b| b.primary())
                            .disabled(invalid || self.sending)
                            .on_click(cx.listener(move |this, _, _, cx| this.submit(action.clone(), Some((i, b)), cx))),
                    );
                }
            } else {
                actions = actions.child(
                    Button::new(SharedString::from(id.clone()))
                        .min_h(crate::settings_page::control_height(cx))
                        .label(a.label.clone())
                        .when(a.emphasis() == Emphasis::Primary, |b| b.primary())
                        .when(a.emphasis() == Emphasis::Danger, |b| b.danger())
                        .disabled(self.sending || invalid && !dokime_presentation::cycle::withdraws(&id))
                        .on_click(cx.listener(move |this, _, _, cx| this.submit(id.clone(), None, cx))),
                );
            }
        }
        body.children(self.error.clone().map(|e| div().text_color(cx.theme().danger).child(e))).child(actions)
    }
}
