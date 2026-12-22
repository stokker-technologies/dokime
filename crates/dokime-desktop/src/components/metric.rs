// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, v_flex};
use gpui_kit::*;
pub fn metric(label: impl Into<SharedString>, value: impl Into<SharedString>, cx: &App) -> Div {
    v_flex()
        .gap_1()
        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(label.into()))
        .child(div().text_lg().font_family(cx.theme().mono_font_family.clone()).child(value.into()))
}
