// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{
    assets::IconName,
    component::{Icon, h_flex},
    *,
};

pub fn section_title(label: &str, closed: bool) -> Div {
    let icon = if closed { IconName::ChevronRight } else { IconName::ChevronDown };
    h_flex()
        .items_center()
        .gap_2()
        .text_xl()
        .child(Icon::new(icon).size(px(20.)))
        .child(if label.is_empty() { "Overview" } else { label }.to_owned())
}
