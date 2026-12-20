// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, Icon, Sizable, h_flex};
use gpui_kit::{assets::IconName, base::TestTextExt, *};

/// What a section shows in place of its content.
pub enum Notice {
    Loading,
    Empty(SharedString),
    Failed(SharedString),
}

/// One line that says a section is loading, empty or failed, the same in every section.
pub fn notice(notice: Notice, cx: &App) -> Div {
    let (icon, text, color) = match notice {
        Notice::Loading => (IconName::Loader, SharedString::from("Loading…"), cx.theme().muted_foreground),
        Notice::Empty(text) => (IconName::Info, text, cx.theme().muted_foreground),
        Notice::Failed(text) => (IconName::CircleAlert, text, cx.theme().danger),
    };
    h_flex()
        .gap_2()
        .min_h(crate::settings_page::row_height(cx))
        .text_sm()
        .text_color(color)
        .child(Icon::new(icon).small())
        .child(div().min_w_0().child(text.clone().test_text(text)))
}
