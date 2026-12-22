// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::ActiveTheme;
use gpui_kit::*;
pub fn path_pill(path: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .bg(cx.theme().muted)
        .rounded(cx.theme().radius)
        .px_2()
        .py_1()
        .font_family(cx.theme().mono_font_family.clone())
        .text_xs()
        .child(path.into())
}
