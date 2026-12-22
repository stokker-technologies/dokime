// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The one compact table style: records, steps, statistics, comparisons and every other list of
//! rows use these pieces, so headers, row heights and borders read the same everywhere.

use component::scroll::ScrollableElement as _;
use component::{ActiveTheme, h_flex, v_flex};
use dokime_presentation::quantity::Quantity;
use gpui_kit::{
    base::{SelectableText, TestSupportExt, TestTextExt},
    prelude::FluentBuilder,
    *,
};
use std::rc::Rc;

use super::quantity;

/// How wide a column is: in rems, so it follows the text size; as a part of the row; or the rest.
#[derive(Clone, Copy)]
pub enum Width {
    Rems(f32),
    Part(f32),
    Rest,
}

pub struct Column {
    pub label: SharedString,
    pub width: Width,
}

pub enum Cell {
    Text(SharedString),
    /// Numbers and times, in the monospaced face so columns line up.
    Mono(SharedString),
    /// A value with its unit muted after it.
    Value(Quantity),
    /// A value that stands out, such as one that differs between compared runs.
    Marked(Quantity),
    Element(AnyElement),
    /// An element and the text it stands for, which a click on the row copies.
    Named(AnyElement, SharedString),
}

impl Cell {
    fn text(&self) -> SharedString {
        match self {
            Cell::Text(text) | Cell::Mono(text) | Cell::Named(_, text) => text.clone(),
            Cell::Value(value) | Cell::Marked(value) => value.to_string().into(),
            Cell::Element(_) => SharedString::default(),
        }
    }
}

pub type Open = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Row {
    pub cells: Vec<Cell>,
    /// What a click or tap on the row does; without one it copies the row's value.
    pub open: Option<Open>,
}

pub struct CompactTable {
    pub id: SharedString,
    /// The row a picker has chosen, drawn highlighted and announced as selected.
    pub selected: Option<usize>,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

impl CompactTable {
    pub fn render(self, cx: &App) -> Stateful<Div> {
        let widths: Vec<Width> = self.columns.iter().map(|c| c.width).collect();
        let header = header_row(cx).children(self.columns.into_iter().map(|c| cell(c.width).child(c.label)));
        let rows = self.rows.into_iter().enumerate().map(|(index, row)| {
            let copied = value(&row.cells);
            let chosen = self.selected == Some(index);
            let mut line = body_row(cx)
                .id(("row", index))
                .when(self.selected.is_some(), |line| {
                    let name = row.cells.first().map(Cell::text).unwrap_or_default();
                    line.aria_selected(chosen).aria_label(name)
                })
                .when(chosen, |line| line.bg(cx.theme().accent).font_weight(FontWeight::SEMIBOLD));
            for (cell_value, width) in row.cells.into_iter().zip(&widths) {
                line = line.child(match cell_value {
                    Cell::Text(text) => cell(*width).truncate().child(text),
                    Cell::Mono(text) => cell(*width).truncate().font_family(cx.theme().mono_font_family.clone()).child(text),
                    Cell::Value(value) => cell(*width).child(quantity(&value, cx)),
                    Cell::Marked(value) => {
                        cell(*width).font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().warning).child(quantity(&value, cx))
                    }
                    Cell::Element(element) | Cell::Named(element, _) => cell(*width).child(element),
                });
            }
            match (row.open, copied) {
                (Some(open), _) => line
                    .cursor_pointer()
                    .hover(|s| s.bg(cx.theme().table_hover))
                    .on_click(move |_, window, cx| open(window, cx))
                    .test_support()
                    .into_any_element(),
                (None, Some((label, value))) => {
                    let id = ("row", index).into();
                    super::Copyable { row: line, id, label, value }.into_any_element()
                }
                (None, None) => line.test_support().into_any_element(),
            }
        });
        frame(cx).id(self.id).child(header).children(rows)
    }
}

/// What a click on a row copies: its last cell with text, named by its first.
fn value(cells: &[Cell]) -> Option<(SharedString, SharedString)> {
    let texts = || cells.iter().map(Cell::text).enumerate().filter(|(_, text)| !text.is_empty());
    let (last, value) = texts().next_back()?;
    let label = texts().next().filter(|(first, _)| *first != last).map(|(_, text)| text).unwrap_or_default();
    Some((label, value))
}

/// Label and value pairs, each value selectable and preformatted, for detail dialogs.
pub fn fields(id: &'static str, pairs: &[(SharedString, SharedString)], cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    v_flex().id(id).max_h(rems(32.)).overflow_y_scrollbar().pr(super::SCROLL_GUTTER).gap_3().text_sm().children(
        pairs.iter().enumerate().map(|(i, (label, value))| {
            // Label above a read-only box, like the log viewer: every value looks the same and wraps.
            v_flex().w_full().gap_1().child(div().text_xs().text_color(theme.muted_foreground).child(label.clone())).child(
                div()
                    .w_full()
                    .min_w_0()
                    .px_2()
                    .py_1p5()
                    .bg(theme.popover)
                    .border_1()
                    .border_color(theme.border)
                    .rounded(theme.radius)
                    .font_family(theme.mono_font_family.clone())
                    .whitespace_normal()
                    .child(SelectableText::new((id, i), value.clone()).test_text(value.clone())),
            )
        }),
    )
}

/// A detail dialog's width: roomy on a desktop, never wider than the window.
pub fn detail_width(window: &Window) -> Pixels {
    (window.rem_size() * 44.).min(window.viewport_size().width - px(48.))
}

/// The bordered box around a table.
pub fn frame(cx: &App) -> Div {
    v_flex().w_full().min_w_0().border_1().border_color(cx.theme().border).rounded(cx.theme().radius).overflow_hidden().text_sm()
}

pub fn header_row(cx: &App) -> Div {
    h_flex()
        .w_full()
        .flex_shrink_0()
        .h(crate::settings_page::row_height(cx))
        .px_2()
        .gap_2()
        .bg(cx.theme().muted)
        .text_color(cx.theme().muted_foreground)
        .whitespace_nowrap()
}

pub fn body_row(cx: &App) -> Div {
    h_flex()
        .w_full()
        .flex_shrink_0()
        .min_h(crate::settings_page::row_height(cx))
        .px_2()
        .gap_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .whitespace_nowrap()
}

pub fn cell(width: Width) -> Div {
    match width {
        Width::Rems(w) => div().w(rems(w)).flex_shrink_0(),
        Width::Part(part) => div().w(relative(part)).min_w_0(),
        Width::Rest => div().flex_1().min_w_0(),
    }
}
