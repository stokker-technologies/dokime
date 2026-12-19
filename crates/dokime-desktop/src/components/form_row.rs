// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::h_flex;
use gpui_kit::*;
pub fn form_row(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    h_flex().gap_4().child(div().flex_1().text_sm().child(label.into())).child(control)
}
