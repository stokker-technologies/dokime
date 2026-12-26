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

pub fn section_title(label: &str, closed: bool, cx: &App) -> Div {
    let icon = if closed { IconName::ChevronRight } else { IconName::ChevronDown };
    h_flex()
        .items_center()
        .gap_2()
        // A level below page sections, so nested report sections read as part of the report.
        .text_lg()
        .font_family(crate::fonts::heading(cx))
        .font_weight(FontWeight::MEDIUM)
        .child(Icon::new(icon).size(rems(1.1)))
        .child(if label.is_empty() { "Overview" } else { label }.to_owned())
}
