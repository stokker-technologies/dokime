// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::*;
pub struct ErrorCard {
    pub title: SharedString,
    pub message: SharedString,
    pub details: Option<SharedString>,
    pub recovery: Vec<AnyElement>,
}
impl ErrorCard {
    pub fn render(self, cx: &App) -> Div {
        super::card(
            v_flex()
                .gap_2()
                .text_sm()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().danger).child(self.title))
                .child(self.message)
                .children(self.details.map(|details| super::path_pill(details, cx)))
                .child(h_flex().gap_2().children(self.recovery)),
            cx,
        )
    }
}
