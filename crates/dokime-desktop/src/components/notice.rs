// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The one state card: what any section, table, list or plot shows in place of its content.
//! Every state has its icon and colour, and all of them sit centred with the same padding.

use component::{ActiveTheme, Icon, Sizable, h_flex, spinner::Spinner, v_flex};
use gpui_kit::{assets::IconName, base::TestTextExt, *};

/// What a place shows instead of its content.
pub enum Notice {
    /// The first read has not answered yet.
    Loading,
    /// Live and waiting on something to arrive, such as samples.
    Waiting(SharedString),
    /// Live but trailing its sources.
    Behind(SharedString),
    /// Read, and there is nothing.
    Empty(SharedString),
    /// The read failed; the text says why.
    Failed(SharedString),
}

/// The state, centred and coloured, without a frame: for places that are already a card, such
/// as a plot panel or a table body.
pub fn notice(notice: Notice, cx: &App) -> Div {
    notice_with(notice, None, cx)
}

/// [`notice`] with a quieter second line under the state.
pub fn notice_with(notice: Notice, detail: Option<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    let (text, color, busy, icon) = match notice {
        Notice::Loading => (SharedString::from("Loading…"), theme.muted_foreground, true, None),
        Notice::Waiting(text) => (text, theme.info, true, None),
        Notice::Behind(text) => (text, theme.warning, false, Some(IconName::TriangleAlert)),
        Notice::Empty(text) => (text, theme.muted_foreground, false, Some(IconName::Info)),
        Notice::Failed(text) => (text, theme.danger, false, Some(IconName::CircleAlert)),
    };
    let head = h_flex()
        .gap_2()
        .items_center()
        .text_color(color)
        .children(busy.then(|| Spinner::new().small().color(color)))
        .children(icon.map(|icon| Icon::new(icon).small()))
        .child(div().min_w_0().child(text.clone().test_text(text)));
    v_flex()
        .w_full()
        .min_w_0()
        .py_6()
        .px_4()
        .gap_1()
        .items_center()
        .justify_center()
        .text_center()
        .text_sm()
        .child(head)
        .children(detail.filter(|d| !d.is_empty()).map(|d| div().text_xs().text_color(theme.muted_foreground).child(d)))
}

/// [`notice`] in its own bordered card, for places with no card around them.
pub fn notice_card(notice: Notice, cx: &App) -> Div {
    notice_card_with(notice, None, cx)
}

/// [`notice_with`] in its own bordered card.
pub fn notice_card_with(notice: Notice, detail: Option<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div().w_full().border_1().border_color(theme.border).rounded(theme.radius).child(notice_with(notice, detail, cx))
}
