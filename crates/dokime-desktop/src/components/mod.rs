// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod card;
pub use card::*;
mod section;
pub use section::*;
mod metric;
pub use metric::*;
mod status_pill;
pub use status_pill::*;
mod code;
pub use code::*;
mod path_pill;
pub use path_pill::*;
mod markdown;
pub use markdown::*;
mod empty_state;
pub use empty_state::*;
mod form_row;
pub use form_row::*;
mod error_card;
pub use error_card::*;
mod confirm;
pub use confirm::*;
mod pill;
pub use pill::*;

pub(crate) fn menu_item(label: impl Into<gpui_kit::SharedString>) -> gpui_kit::component::menu::PopupMenuItem {
    use gpui_kit::{
        component::{h_flex, menu::PopupMenuItem},
        *,
    };
    let label = label.into();
    let text = label.clone();
    PopupMenuItem::element(move |_, cx| h_flex().min_h(crate::settings_page::row_height(cx)).child(text.clone())).accessibility_label(label)
}
/// Right padding of a scrolling column. The scrollbar's thumb sits 4px inside the column's
/// right edge and is 6px wide; with the 16px page and dialog padding outside the column, this
/// leaves the same 20px between content and thumb as between thumb and the window or dialog edge.
pub const SCROLL_GUTTER: gpui_kit::Pixels = gpui_kit::px(30.);
/// The page's right padding outside its scrolling column (dialogs already pad 16px).
pub const PAGE_EDGE: gpui_kit::Pixels = gpui_kit::px(16.);

mod compact_table;
pub use compact_table::*;
mod notice;
pub use notice::*;
mod content_width;
pub use content_width::*;
