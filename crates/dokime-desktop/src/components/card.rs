// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, v_flex};
use gpui_kit::*;
pub fn card(content: impl IntoElement, cx: &App) -> Div {
    v_flex().p_4().gap_3().rounded(cx.theme().radius).bg(cx.theme().group_box).border_1().border_color(cx.theme().border).child(content)
}
