// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Modal dialogs on one frame: a title, a body and one row of buttons. A dialog that does something
//! ends in Cancel and a button that names the action, with Esc as Cancel and Enter as that button;
//! one that only shows something ends in Close.

use component::{
    Disableable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
};
use gpui_kit::{prelude::FluentBuilder, *};
use std::rc::Rc;

/// The key context of what Enter presses itself.
const BUTTONS: &str = "DialogButtons";

type Accept = Rc<dyn Fn(&mut Window, &mut App)>;
type Body = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
/// Reads something of the dialog as it stands now.
type Read<T> = Rc<dyn Fn(&App) -> T>;

/// The button that carries out a dialog, as it stands now.
#[derive(Clone)]
pub struct Submit {
    pub label: SharedString,
    pub destructive: bool,
    pub enabled: bool,
}

/// A dialog around a body, which should only read state: it is built again on every redraw, and so
/// are the buttons.
pub struct Form {
    pub title: SharedString,
    /// In rems; a small window narrows it.
    pub width: f32,
    pub body: Body,
    /// `None` leaves only Close.
    pub submit: Read<Option<Submit>>,
    /// Further buttons, such as Back, at the start of the row.
    pub others: Read<Vec<Button>>,
    /// Runs on Enter and on the submit button, only while that is enabled.
    pub accept: Accept,
    /// Leaves closing to `accept`, for work that can fail and should say why.
    pub keep_open: bool,
}

/// A yes-or-no question before a step. Only its button or Enter goes ahead.
pub struct Confirm {
    pub title: SharedString,
    pub description: SharedString,
    pub action: SharedString,
    pub destructive: bool,
}

/// Lets Enter press the button that has the focus, such as Cancel, rather than submit the dialog.
pub fn bind(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", NoAction, Some(BUTTONS))]);
}

impl Submit {
    pub fn new(label: impl Into<SharedString>, enabled: bool) -> Self {
        Self {
            label: label.into(),
            destructive: false,
            enabled,
        }
    }
}

impl Default for Form {
    fn default() -> Self {
        Self {
            title: SharedString::default(),
            width: 30.,
            body: Rc::new(|_, _| Empty.into_any_element()),
            submit: Rc::new(|_| None),
            others: Rc::new(|_| vec![]),
            accept: Rc::new(|_, _| {}),
            keep_open: false,
        }
    }
}

impl Form {
    pub fn open(self, window: &mut Window, cx: &mut App) {
        let Self {
            title,
            width: rems,
            body,
            submit,
            others,
            accept,
            keep_open,
        } = self;
        let state = submit.clone();
        let press: Accept = Rc::new(move |window, cx| {
            if state(cx).is_some_and(|submit| submit.enabled) {
                if !keep_open {
                    window.close_dialog(cx);
                }
                accept(window, cx);
            }
        });
        let rest = cx.focus_handle().tab_stop(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            let (press, submit) = (press.clone(), submit(cx));
            // With nothing to submit, Enter presses the body's own buttons too.
            let body = div().when(submit.is_none(), |body| body.key_context(BUTTONS)).child(body(window, cx));
            dialog
                .centered()
                .title(title.clone())
                .width(width(rems, window))
                .child(body)
                .footer(footer(others(cx), submit, press.clone(), &rest, cx))
                .on_ok(move |_, window, cx| {
                    press(window, cx);
                    false
                })
        });
    }
}

impl Confirm {
    pub fn open(self, window: &mut Window, cx: &mut App, accept: impl Fn(&mut Window, &mut App) + 'static) {
        let press: Accept = Rc::new(move |window, cx| {
            window.close_dialog(cx);
            accept(window, cx);
        });
        let submit = Submit {
            label: self.action,
            destructive: self.destructive,
            enabled: true,
        };
        let rest = cx.focus_handle().tab_stop(true);
        // An alert, so that assistive technology reads the question out.
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let press = press.clone();
            dialog
                .centered()
                .title(self.title.clone())
                .description(self.description.clone())
                .footer(footer(vec![], Some(submit.clone()), press.clone(), &rest, cx))
                .on_ok(move |_, window, cx| {
                    press(window, cx);
                    false
                })
        });
    }
}

/// The width of a dialog `rems` wide, or what a smaller window leaves for it.
pub fn width(rems: f32, window: &Window) -> Pixels {
    (window.rem_size() * rems).min(window.viewport_size().width - px(48.))
}

/// The row of buttons. `rest` comes before them in the tab order, so a dialog without fields opens
/// with the focus there and Enter submits it.
fn footer(others: Vec<Button>, submit: Option<Submit>, press: Accept, rest: &FocusHandle, cx: &App) -> Div {
    let height = crate::settings_page::control_height(cx);
    let hint = |key: &'static str| div().ml_1p5().text_xs().opacity(0.6).child(key);
    let dismiss = if submit.is_some() { "Cancel" } else { "Close" };
    let buttons = h_flex()
        .key_context(BUTTONS)
        .w_full()
        .flex_wrap()
        .gap_2()
        .children(others.into_iter().map(|button| button.min_h(height)))
        .child(div().flex_1())
        .child(
            Button::new("dialog-cancel").min_h(height).label(dismiss).child(hint("Esc")).on_click(|_, window, cx| window.close_dialog(cx)),
        )
        .children(submit.map(|submit| {
            let button = Button::new("dialog-submit").min_h(height).label(submit.label).disabled(!submit.enabled).child(hint("Enter"));
            let button = if submit.destructive { button.danger() } else { button.primary() };
            button.on_click(move |_, window, cx| press(window, cx))
        }));
    div().w_full().track_focus(rest).child(buttons)
}

#[cfg(test)]
mod tests {
    use super::{Confirm, Form, Submit};
    use crate::testing::{act, open};
    use gpui_kit::{Empty, TestAppContext, component::WindowExt, test::TestWindowExt};
    use std::{cell::Cell, rc::Rc};

    #[gpui_kit::test]
    fn enter_does_only_what_the_button_would(cx: &mut TestAppContext) {
        let (handle, _) = open(cx, |_, _| Empty);
        let (enabled, accepted) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
        let (state, count) = (enabled.clone(), accepted.clone());
        act(handle, cx, |w, cx| {
            Form {
                title: "Rename".into(),
                submit: Rc::new(move |_| Some(Submit::new("Rename", state.get()))),
                accept: Rc::new(move |_, _| count.set(count.get() + 1)),
                ..Default::default()
            }
            .open(w, cx)
        });
        act(handle, cx, |w, cx| {
            assert_eq!(w.find("dialog-submit").disabled(), Some(true));
            w.press("enter", cx);
            assert!(w.has_active_dialog(cx));
        });
        assert_eq!(accepted.get(), 0);
        enabled.set(true);
        act(handle, cx, |w, cx| w.press("enter", cx));
        assert_eq!(accepted.get(), 1);
        act(handle, cx, |w, cx| assert!(!w.has_active_dialog(cx)));
    }

    #[gpui_kit::test]
    fn a_confirmed_step_may_ask_again(cx: &mut TestAppContext) {
        let ask = |title: &'static str| Confirm {
            title: title.into(),
            description: "It cannot be undone.".into(),
            action: title.into(),
            destructive: true,
        };
        let (handle, _) = open(cx, |_, _| Empty);
        let accepted = Rc::new(Cell::new(false));
        let done = accepted.clone();
        act(handle, cx, |w, cx| {
            ask("Seal").open(w, cx, move |w, cx| {
                let done = done.clone();
                ask("Delete").open(w, cx, move |_, _| done.set(true));
            })
        });
        act(handle, cx, |w, cx| w.press("enter", cx));
        act(handle, cx, |w, cx| {
            assert!(w.has_active_dialog(cx) && !accepted.get(), "the second question stays open");
            w.press("escape", cx);
        });
        act(handle, cx, |w, cx| assert!(!w.has_active_dialog(cx) && !accepted.get()));
    }

    #[gpui_kit::test]
    fn enter_on_a_focused_button_presses_that_button(cx: &mut TestAppContext) {
        let (handle, _) = open(cx, |_, _| Empty);
        let accepted = Rc::new(Cell::new(false));
        let done = accepted.clone();
        act(handle, cx, |w, cx| {
            Confirm {
                title: "Seal?".into(),
                description: "It cannot be undone.".into(),
                action: "Seal".into(),
                destructive: true,
            }
            .open(w, cx, move |_, _| done.set(true))
        });
        act(handle, cx, |w, cx| {
            while w.find("dialog-cancel").focused() != Some(true) {
                w.press("tab", cx);
            }
            w.press("enter", cx);
        });
        act(handle, cx, |w, cx| assert!(!w.has_active_dialog(cx)));
        assert!(!accepted.get());
    }
}
