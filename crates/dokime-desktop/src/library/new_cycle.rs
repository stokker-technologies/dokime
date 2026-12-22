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
    cycles::Picker,
    parameters::Editor,
    route::Route,
    state::{Change, Session},
};
use component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Textarea, TextareaState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_sdk::{Metadata, Parameter, ParameterExpression, Value, ValueType, parameter_expression, value::Kind};
use gpui_kit::*;

pub(crate) fn new_cycle(session: Entity<Session>, window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx| Form::new(session, None, window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        let owner = form.clone();
        dialog.centered().title("New Cycle").child(form.clone()).on_ok(move |_, w, cx| {
            owner.update(cx, |form, cx| form.create(w, cx));
            false
        })
    });
}

/// Emitted once the cycle exists and the picker it was opened for has selected it.
pub(super) struct Created;

pub(super) struct Form {
    session: Entity<Session>,
    picker: Option<Entity<Picker>>,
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
    pub(super) fn new(session: Entity<Session>, picker: Option<Entity<Picker>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
            picker,
            editor,
            description,
            error: None,
            busy: false,
            disconnected: false,
        }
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
            label,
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
                        if let Some(picker) = this.picker.clone() {
                            let _ = handle.update(cx, |_, window, cx| picker.update(cx, |p, cx| p.select(cycle, window, cx)));
                            cx.emit(Created);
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
            .child(
                div().flex().justify_end().child(
                    Button::new("create")
                        .min_h(crate::settings_page::control_height(cx))
                        .primary()
                        .disabled(self.busy)
                        .label("Create Cycle")
                        .on_click(cx.listener(|this, _, w, cx| this.create(w, cx))),
                ),
            )
    }
}
