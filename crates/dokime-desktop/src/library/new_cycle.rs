// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! A new cycle's settings, drawn by the same parameter form as a case's: a name (today's date and
//! time unless changed), a description and Continue Automatically. It opens as its own dialog from
//! the Cycles page, and in place inside Add to Cycle so no third dialog opens.

use super::context;
use crate::{
    client,
    parameters::Editor,
    route::Route,
    state::{Change, Session},
};
use component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Textarea, TextareaState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_sdk::{Metadata, Parameter, ParameterExpression, Value, ValueType, parameter_expression, value::Kind};
use gpui_kit::*;

pub(crate) fn new_cycle(session: Entity<Session>, window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx| Form::new(session, false, window, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        let owner = form.clone();
        let footer = form.update(cx, |form, cx| form.footer(cx));
        dialog.centered().title("New Cycle").child(form.clone()).footer(footer).on_ok(move |_, w, cx| {
            owner.update(cx, |form, cx| form.create(w, cx));
            false
        })
    });
}

/// Emitted by an embedded form once its cycle exists.
pub(super) struct Created {
    pub id: String,
    pub name: String,
}

pub(super) struct Form {
    session: Entity<Session>,
    /// Drawn inside Add to Cycle, whose footer creates the cycle, instead of in a dialog of its own.
    embedded: bool,
    editor: Editor,
    /// A full-width text area under the other settings.
    description: Entity<TextareaState>,
    error: Option<String>,
    busy: bool,
    disconnected: bool,
}

impl EventEmitter<Created> for Form {}

/// The cycle's settings as parameters, so the shared form draws them like a case's.
fn settings() -> Vec<Parameter> {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    let field = |identifier: &str, label: &str, value_type: ValueType, default: Option<Kind>, required: bool| Parameter {
        metadata: Some(Metadata {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        }),
        r#type: value_type as i32,
        required,
        expression: default.map(|kind| ParameterExpression {
            kind: Some(parameter_expression::Kind::Literal(Value { kind: Some(kind) })),
        }),
        ..Default::default()
    };
    vec![
        field("name", "Name", ValueType::Text, Some(Kind::Text(now)), true),
        field("continue_automatically", "Continue Automatically", ValueType::Boolean, Some(Kind::Boolean(true)), false),
    ]
}

impl Form {
    pub(super) fn new(session: Entity<Session>, embedded: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.disconnected = true;
                cx.notify()
            }
        })
        .detach();
        let editor = Editor::new(&settings(), window, cx);
        for input in editor.inputs() {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        let description = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder("Optional"));
        Self {
            session,
            embedded,
            editor,
            description,
            error: None,
            busy: false,
            disconnected: false,
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.busy
    }

    fn footer(&self, cx: &Context<Self>) -> Div {
        let height = crate::settings_page::control_height(cx);
        h_flex()
            .justify_end()
            .gap_2()
            .child(Button::new("cancel").min_h(height).label("Cancel").on_click(|_, w, cx| w.close_dialog(cx)))
            .child(
                Button::new("create")
                    .min_h(height)
                    .primary()
                    .disabled(self.busy || self.disconnected)
                    .label("Create Cycle")
                    .on_click(cx.listener(|this, _, w, cx| this.create(w, cx))),
            )
    }

    pub(super) fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.disconnected {
            return;
        }
        let defaults = settings();
        let default_name = match defaults[0].expression.as_ref().and_then(|e| e.kind.as_ref()) {
            Some(parameter_expression::Kind::Literal(Value { kind: Some(Kind::Text(t)), .. })) => t.clone(),
            _ => String::new(),
        };
        let typed = self.editor.raw(0, cx);
        let label = if typed.is_empty() { default_name } else { typed };
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let metadata = Metadata {
            label: label.clone(),
            description: self.description.read(cx).value().trim().to_owned(),
            ..Default::default()
        };
        let automatic = self.editor.raw(1, cx) != "false";
        self.busy = true;
        self.error = None;
        cx.notify();
        let handle = window.window_handle();
        client::unary(
            cx,
            async move {
                let options = api::CyclesCreateOptions {
                    context: context(&host)?,
                    ..Default::default()
                };
                let created =
                    host.client().cycles.create_with(vec![], metadata, automatic, "", crate::settings::operator(), options).await?;
                created.cycle.map(|c| c.cycle_id).ok_or_else(|| tonic::Status::internal("Missing cycle."))
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(_) if this.disconnected => return,
                    Ok(cycle) => {
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
                        if this.embedded {
                            cx.emit(Created { id: cycle, name: label });
                            return;
                        }
                        let session = this.session.clone();
                        let _ = handle.update(cx, |_, window, cx| {
                            window.close_dialog(cx);
                            session.update(cx, |s, cx| {
                                s.navigate(
                                    Route::Cycle {
                                        cycle,
                                        case: None,
                                        execution: None,
                                        focus: false,
                                    },
                                    cx,
                                )
                            });
                        });
                    }
                    Err(e) => this.error = Some(crate::client::reason(&e).into()),
                }
                cx.notify()
            },
        )
        .detach()
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = v_flex().gap_3();
        if self.disconnected {
            return body.child("The backend changed. Reopen the dialog to continue.");
        }
        body.child(self.editor.render(None, self.busy, 2, &[0, 1], cx))
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_sm().child("Description"))
                    .child(Textarea::new(&self.description).w_full().readonly(self.busy)),
            )
            .children(self.error.clone().map(|e| div().text_color(cx.theme().danger).child(e)))
    }
}
