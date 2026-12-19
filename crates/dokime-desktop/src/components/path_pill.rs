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
    div().bg(cx.theme().muted).rounded_md().px_2().py_1().font_family("Roboto Mono").text_xs().child(path.into())
}
