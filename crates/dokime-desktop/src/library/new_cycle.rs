// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::context;
use crate::{
    client,
    cycles::Picker,
    route::Route,
    state::{Change, Session},
};
use component::{
    ActiveTheme, Disableable, WindowExt,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_sdk::Metadata;
use gpui_kit::*;

pub(crate) fn new_cycle(session: Entity<Session>, window: &mut Window, cx: &mut App) {
    open(session, None, window, cx)
}

pub(super) fn open(session: Entity<Session>, picker: Option<Entity<Picker>>, window: &mut Window, cx: &mut App) {
    let form = cx.new(|cx: &mut Context<Form>| {
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.disconnected = true;
                cx.notify()
            }
        })
        .detach();
        Form {
            session,
            picker,
            automatic: true,
            busy: false,
            disconnected: false,
            error: None,
            label: cx.new(|cx| InputState::new(window, cx).placeholder("Cycle Name")),
            description: cx.new(|cx| InputState::new(window, cx).placeholder("Description (Optional)")),
        }
    });
    window.open_dialog(cx, move |dialog, _, _| {
        let owner = form.clone();
        dialog.centered().title("New Cycle").child(form.clone()).on_ok(move |_, w, cx| {
            owner.update(cx, |form, cx| form.create(w, cx));
            false
        })
    });
}

struct Form {
    session: Entity<Session>,
    picker: Option<Entity<Picker>>,
    label: Entity<InputState>,
    description: Entity<InputState>,
    automatic: bool,
    error: Option<String>,
    busy: bool,
    disconnected: bool,
}

impl Form {
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.disconnected {
            return;
        }
        let label = self.label.read(cx).value().trim().to_owned();
        if label.is_empty() {
            self.error = Some("Enter a cycle name.".into());
            cx.notify();
            return;
        }
        let Some(host) = self.session.read(cx).client.clone() else { return };
        let metadata = Metadata {
            label,
            description: self.description.read(cx).value().to_string(),
            ..Default::default()
        };
        let automatic = self.automatic;
        self.busy = true;
        cx.notify();
        let handle = window.window_handle();
        client::unary(
            cx,
            async move {
                let options = api::CyclesCreateOptions {
                    context: context(&host)?,
                    ..Default::default()
                };
                let created = host.client().cycles.create_with(vec![], metadata, automatic, "", options).await?;
                created.cycle.map(|c| c.cycle_id).ok_or_else(|| tonic::Status::internal("Missing cycle."))
            },
            move |this, result, cx| {
                this.busy = false;
                match result {
                    Ok(_) if this.disconnected => return,
                    Ok(cycle) => {
                        this.session.update(cx, |s, cx| s.invalidate(Change::Runtime, cx));
                        let _ = handle.update(cx, |_, window, cx| {
                            window.close_dialog(cx);
                            if let Some(picker) = &this.picker {
                                picker.update(cx, |p, cx| p.select(cycle, window, cx));
                            } else {
                                this.session.update(cx, |s, cx| {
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
                            }
                        });
                    }
                    Err(e) => this.error = Some(e.message().into()),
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
        body.child(Input::new(&self.label).min_h(crate::settings_page::control_height(cx)))
            .child(Input::new(&self.description).min_h(crate::settings_page::control_height(cx)))
            .child(Checkbox::new("automatic").label("Continue Automatically").checked(self.automatic).on_click(cx.listener(
                |this, checked, _, cx| {
                    this.automatic = *checked;
                    cx.notify()
                },
            )))
            .children(self.error.clone().map(|e| div().text_color(cx.theme().danger).child(e)))
            .child(
                Button::new("create")
                    .min_h(crate::settings_page::control_height(cx))
                    .primary()
                    .disabled(self.busy)
                    .label("Create Cycle")
                    .on_click(cx.listener(|this, _, w, cx| this.create(w, cx))),
            )
    }
}
