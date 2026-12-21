// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Notice, notice_card_with};
use gpui_kit::*;

/// An empty place with a title and a quieter description: the shared state card.
pub fn empty_state(title: impl Into<SharedString>, description: impl Into<SharedString>, cx: &App) -> Div {
    notice_card_with(Notice::Empty(title.into()), Some(description.into()), cx)
}
