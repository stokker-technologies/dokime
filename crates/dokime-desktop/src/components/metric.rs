// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, v_flex};
use dokime_presentation::quantity::Quantity;
use gpui_kit::*;

pub fn metric(label: impl Into<SharedString>, value: &Quantity, cx: &App) -> Div {
    v_flex()
        .gap_1()
        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(label.into()))
        .child(super::quantity(value, cx).text_lg())
}
