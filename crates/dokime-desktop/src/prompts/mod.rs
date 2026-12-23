// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod answer;

use super::*;
use answer::{Answer, opening, read, text};
use component::{
    Selectable,
    input::{Input, InputEvent, InputState},
    switch::Switch,
};
use dokime_sdk::{MapValue, Parameter, PromptDefinition, ValueType};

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

pub(super) fn title(p: &PromptDefinition) -> String {
    p.metadata.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Operator Input".into())
}

/// The operator's answer to a prompt, as the host takes it.
#[derive(Clone, Default)]
struct Submission {
    choice: String,
    values: MapValue,
    accepted: bool,
}

pub(super) struct Form {
    session: Entity<Session>,
    id: String,
    prompt: PromptDefinition,
    fields: Vec<(Parameter, Entity<InputState>)>,
    sending: bool,
    error: Option<String>,
}

impl Form {
    pub fn new(session: Entity<Session>, id: String, mut prompt: PromptDefinition, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fields = std::mem::take(&mut prompt.fields)
            .into_iter()
            .map(|field| {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(opening(&field)));
                cx.subscribe(&input, |_, _, _: &InputEvent, cx| cx.notify()).detach();
                (field, input)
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

    fn submit(&mut self, answer: Submission, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone().filter(|_| !self.sending) else { return };
        self.sending = true;
        self.error = None;
        cx.notify();
        let id = self.id.clone();
        client::unary(
            cx,
            async move {
                let options = api::PromptsAnswersCreateOptions {
                    context: data::options(&host)?,
                    ..Default::default()
                };
                host.client().prompts.answers.create_with(id, answer.choice, answer.values, answer.accepted, options).await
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

    /// One field: its label with what it still needs or accepts at the right end, then its control.
    fn field(&self, index: usize, field: &Parameter, input: &Entity<InputState>, answer: &Answer, cx: &App) -> Div {
        let raw = input.read(cx).value();
        let (label, unit) = crate::parameters::declared(field);
        let height = crate::settings_page::control_height(cx);
        let missing = (*answer == Answer::Missing).then(|| div().text_color(cx.theme().warning).child("Needs an Answer"));
        let accepts = crate::parameters::limits(field).or_else(|| (!field.required).then(|| "Optional".into()));
        let accepts = accepts.map(|accepts| div().text_color(cx.theme().muted_foreground).child(accepts));
        let hint = h_flex().flex_shrink_0().gap_2().text_xs().children(missing).children(accepts);
        let set = |value: String| {
            let input = input.clone();
            move |window: &mut Window, cx: &mut App| input.update(cx, |input, cx| input.set_value(value.clone(), window, cx))
        };
        let flag = field.r#type() == ValueType::Boolean;
        let control = if flag && !opening(field).is_empty() {
            let (on, off) = (set("true".into()), set("false".into()));
            h_flex().min_h(height).child(
                Switch::new(("flag", index))
                    .checked(raw == "true")
                    .disabled(self.sending)
                    .on_change(move |checked: &bool, window, cx| if *checked { on(window, cx) } else { off(window, cx) }),
            )
        } else if flag || !field.choices.is_empty() && field.r#type() != ValueType::List {
            // A Switch Would State an Answer Nobody Gave, so an Open Yes or No Reads as a Choice.
            let offered: Vec<(String, String)> = if flag {
                [("true", "Yes"), ("false", "No")].map(|(value, label)| (value.into(), label.into())).into()
            } else {
                field.choices.iter().map(|choice| (text(choice), text(choice))).collect()
            };
            h_flex().flex_wrap().gap_1().children(offered.into_iter().enumerate().map(|(i, (value, label))| {
                let selected = raw == value;
                let pick = set(if selected && !field.required { String::new() } else { value });
                Button::new(SharedString::from(format!("choice-{index}-{i}")))
                    .min_h(height)
                    .small()
                    .label(label)
                    .selected(selected)
                    .disabled(self.sending)
                    .on_click(move |_, window, cx| pick(window, cx))
            }))
        } else {
            let unit = (!unit.is_empty()).then(|| div().text_sm().text_color(cx.theme().muted_foreground).child(unit));
            div().child(Input::new(input).min_h(height).disabled(self.sending).when_some(unit, |input, unit| input.suffix(unit)))
        };
        let description = field.metadata.as_ref().map(|metadata| metadata.description.trim().to_owned()).filter(|text| !text.is_empty());
        v_flex()
            .gap_0p5()
            .child(h_flex().justify_between().gap_2().text_sm().child(label).child(hint))
            .children(description.map(|text| div().text_xs().text_color(cx.theme().muted_foreground).child(text)))
            .child(control)
            .children(match answer {
                Answer::Invalid(expected) => Some(div().text_sm().text_color(cx.theme().danger).child(expected.clone())),
                _ => None,
            })
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = title(&self.prompt);
        let detail = self.prompt.message.trim();
        let answers: Vec<Answer> = self.fields.iter().map(|(field, input)| read(field, &input.read(cx).value())).collect();
        let complete = !answers.iter().any(|answer| matches!(answer, Answer::Missing | Answer::Invalid(_)));
        let fields: Vec<Div> = self
            .fields
            .iter()
            .zip(&answers)
            .enumerate()
            .map(|(index, ((field, input), answer))| self.field(index, field, input, answer, cx))
            .collect();
        let given = self.fields.iter().zip(answers).filter_map(|((field, _), answer)| match answer {
            Answer::Given(value) => Some((field.metadata.as_ref()?.identifier.clone(), *value)),
            _ => None,
        });
        let values = MapValue { values: given.collect() };
        let height = crate::settings_page::control_height(cx);
        let button = |id: String, label: String, submission: Submission| {
            Button::new(SharedString::from(id))
                .min_h(height)
                .label(label)
                .disabled(self.sending)
                .on_click(cx.listener(move |this, _, _, cx| this.submit(submission.clone(), cx)))
        };
        let mut actions = vec![button("cancel".into(), "Cancel".into(), Submission::default()).ghost()];
        if self.prompt.choices.is_empty() {
            let submission = Submission {
                values,
                accepted: true,
                ..Default::default()
            };
            actions.push(button("submit".into(), "Submit".into(), submission).primary().disabled(self.sending || !complete));
        }
        for (index, choice) in self.prompt.choices.iter().enumerate() {
            let submission = Submission {
                choice: choice.clone(),
                accepted: true,
                ..Default::default()
            };
            actions.push(button(format!("choice-{index}"), choice.clone(), submission));
        }
        v_flex()
            .gap_3()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(heading.clone()))
            .when(!detail.is_empty() && detail != heading.trim(), |body| body.child(detail.to_owned()))
            .children(fields)
            .children(self.error.clone().map(|error| div().text_color(cx.theme().danger).child(error)))
            .child(h_flex().flex_wrap().justify_end().gap_2().border_t_1().border_color(cx.theme().border).pt_3().children(actions))
    }
}
