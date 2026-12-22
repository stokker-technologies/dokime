// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::*;
pub struct Section {
    pub title: SharedString,
    pub subtitle: SharedString,
    pub actions: Vec<AnyElement>,
    pub body: AnyElement,
}

impl Section {
    pub fn render(self, cx: &App) -> Div {
        v_flex().gap_4().child(heading(self.title, self.subtitle, self.actions, cx)).child(self.body)
    }
}

/// A page or section title: every view titles itself in this one style.
pub fn title(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xl().font_family(crate::fonts::heading(cx)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

pub fn heading(title: SharedString, subtitle: SharedString, actions: Vec<AnyElement>, cx: &App) -> Div {
    h_flex()
        .gap_3()
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .gap_1()
                .child(self::title(title, cx).truncate())
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle)),
        )
        .children(actions)
}
