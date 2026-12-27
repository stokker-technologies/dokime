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
mod quantity;
pub use quantity::*;
mod copyable;
pub use copyable::*;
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
pub mod dialog;
pub use dialog::Confirm;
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

/// Room inside a clipping container for the focus rings of the controls at its edges: a ring is
/// painted 3px outside its control, where the container would cut it off.
pub const FOCUS_ROOM: gpui_kit::Pixels = gpui_kit::px(4.);

/// Widens a clipping container by the room focus rings need, leaving its content in place. The
/// container must not take its size from its parent in percent, which margins do not widen.
pub fn focus_room<E: gpui_kit::Styled>(container: E) -> E {
    container.m(-FOCUS_ROOM).p(FOCUS_ROOM)
}

/// A vertically scrolling column in a dialog, whose focus rings are never cut off. The scrollbar
/// stands in the dialog's own right padding, so the content keeps the dialog's full width.
#[track_caller]
pub fn scroll_column(column: gpui_kit::Stateful<gpui_kit::Div>) -> gpui_kit::Div {
    use gpui_kit::{component::scroll::ScrollableElement as _, *};
    div().m(-FOCUS_ROOM).mr(-PAGE_EDGE).child(column.p(FOCUS_ROOM).pr(PAGE_EDGE).overflow_y_scrollbar())
}

mod compact_table;
pub use compact_table::*;
mod wide_table;
pub use wide_table::*;
mod notice;
pub use notice::*;
mod content_width;
pub use content_width::*;
