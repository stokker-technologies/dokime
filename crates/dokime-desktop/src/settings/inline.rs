// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Settings values edited in place: a text box per value that saves when it loses focus or on
//! Enter, so no setting opens a dialog on top of the Settings dialog.

use super::{Settings, control_height};
use gpui_kit::{
    component::{
        ActiveTheme,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use std::{collections::HashMap, rc::Rc};

type Commit = Rc<dyn Fn(&mut Settings, String, &mut Context<Settings>)>;

#[derive(Default)]
pub(super) struct Inline {
    /// Each box and the value it last showed from the backend.
    boxes: HashMap<SharedString, (Entity<InputState>, String)>,
    /// What saving each box does, as of the latest render.
    commits: HashMap<SharedString, Commit>,
    /// Values rendered this frame, reconciled into the boxes once a window is at hand.
    pending: Vec<(SharedString, String)>,
}

impl Settings {
    /// The control for one inline value: `commit` gets the trimmed text when it changed.
    pub(super) fn inline(
        &self, key: impl Into<SharedString>, value: String, unit: &'static str,
        commit: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
    ) -> impl Fn(&App) -> AnyElement + 'static {
        let key = key.into();
        let mut inline = self.inline.borrow_mut();
        inline.commits.insert(key.clone(), Rc::new(commit));
        inline.pending.push((key.clone(), value));
        let state = inline.boxes.get(&key).map(|(state, _)| state.clone());
        move |cx: &App| match &state {
            Some(state) => {
                let input = Input::new(state).id(key.clone()).w(rems(14.)).min_h(control_height(cx));
                let input =
                    if unit.is_empty() { input } else { input.suffix(div().text_sm().text_color(cx.theme().muted_foreground).child(unit)) };
                // Enter saves the box; it must not also confirm and close the Settings dialog.
                div().on_action(|_: &gpui_kit::component::dialog::Confirm, _, cx| cx.stop_propagation()).child(input).into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    /// Creates boxes for values seen the first time and refreshes unfocused boxes whose backend
    /// value moved; returns whether a box was created, so the page renders again with it.
    pub(super) fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let pending = std::mem::take(&mut self.inline.get_mut().pending);
        let mut created = false;
        for (key, value) in pending {
            if let Some((state, shown)) = self.inline.get_mut().boxes.get_mut(&key) {
                if *shown != value && !state.read(cx).focus_handle(cx).is_focused(window) {
                    state.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
                    *shown = value;
                }
                continue;
            }
            let state = cx.new(|cx| InputState::new(window, cx));
            state.update(cx, |s, cx| s.set_value(value.clone(), window, cx));
            let name = key.clone();
            cx.subscribe_in(&state, window, move |this, state, event: &InputEvent, _, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let text = state.read(cx).value().trim().to_owned();
                let inline = this.inline.get_mut();
                let Some((_, shown)) = inline.boxes.get(&name) else { return };
                if *shown == text {
                    return;
                }
                if let Some(commit) = inline.commits.get(&name).cloned() {
                    commit(this, text, cx)
                }
            })
            .detach();
            self.inline.get_mut().boxes.insert(key, (state, value));
            created = true;
        }
        created
    }
}
