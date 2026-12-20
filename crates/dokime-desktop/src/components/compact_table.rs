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
use component::{ActiveTheme, WindowExt, h_flex, v_flex};
use gpui_kit::{
    base::{SelectableText, TestSupportExt, TestTextExt},
    prelude::FluentBuilder,
    *,
};
use std::rc::Rc;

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
    /// Text that stands out, such as a value that differs between compared runs.
    Marked(SharedString),
    /// A name with its unit symbol muted beside it.
    Unit(SharedString, SharedString),
    /// A measured value in the monospaced face with its unit symbol small and muted after it.
    Value(SharedString, SharedString),
    Element(AnyElement),
}

impl Cell {
    fn text(&self) -> Option<&SharedString> {
        match self {
            Cell::Text(text) | Cell::Mono(text) | Cell::Marked(text) | Cell::Unit(text, _) | Cell::Value(text, _) => Some(text),
            Cell::Element(_) => None,
        }
    }
}

pub type Open = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Row {
    pub cells: Vec<Cell>,
    /// What a click or tap on the row does; without one the row shows its full text.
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
        let labels: Rc<[SharedString]> = self.columns.iter().map(|c| c.label.clone()).collect();
        let header = header_row(cx).children(self.columns.into_iter().map(|c| cell(c.width).child(c.label)));
        let rows = self.rows.into_iter().enumerate().map(|(index, row)| {
            let open = row.open.or_else(|| details(&labels, &row.cells));
            let chosen = self.selected == Some(index);
            let mut line = body_row(cx)
                .id(("row", index))
                .when(self.selected.is_some(), |line| {
                    let name = row.cells.first().and_then(Cell::text).cloned().unwrap_or_default();
                    line.aria_selected(chosen).aria_label(name)
                })
                .when(chosen, |line| line.bg(cx.theme().accent).font_weight(FontWeight::SEMIBOLD));
            for (cell_value, width) in row.cells.into_iter().zip(&widths) {
                line = line.child(match cell_value {
                    Cell::Text(text) => cell(*width).truncate().child(text),
                    Cell::Mono(text) => cell(*width).truncate().font_family(cx.theme().mono_font_family.clone()).child(text),
                    Cell::Marked(text) => {
                        cell(*width).truncate().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().warning).child(text)
                    }
                    Cell::Unit(text, unit) => cell(*width).child(
                        h_flex()
                            .gap_1()
                            .min_w_0()
                            .child(div().min_w_0().truncate().child(text))
                            .child(div().flex_none().text_color(cx.theme().muted_foreground).child(unit)),
                    ),
                    Cell::Value(text, unit) => cell(*width).child(
                        h_flex()
                            .gap_1()
                            .items_baseline()
                            .min_w_0()
                            .child(div().min_w_0().truncate().font_family(cx.theme().mono_font_family.clone()).child(text))
                            .child(div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(unit)),
                    ),
                    Cell::Element(element) => cell(*width).child(element),
                });
            }
            line.when_some(open, |line, open| {
                line.cursor_pointer().hover(|s| s.bg(cx.theme().table_hover)).on_click(move |_, window, cx| open(window, cx))
            })
            .test_support()
        });
        frame(cx).id(self.id).child(header).children(rows)
    }
}

/// Shows a row's full text in a dialog, so text a narrow column cuts off is readable by tap.
fn details(labels: &Rc<[SharedString]>, cells: &[Cell]) -> Option<Open> {
    let mut pairs: Vec<(SharedString, SharedString)> = labels
        .iter()
        .zip(cells)
        .filter_map(|(label, cell)| Some((label.clone(), cell.text()?.clone())))
        .filter(|(_, v)| !v.is_empty())
        .collect();
    // A unit shown muted beside a name keeps its own field, so the dialog does not lose it.
    let units = cells.iter().filter_map(|cell| match cell {
        Cell::Unit(_, unit) if !unit.is_empty() => Some(("Unit".into(), unit.clone())),
        _ => None,
    });
    pairs.extend(units);
    if pairs.is_empty() {
        return None;
    }
    Some(Rc::new(move |window: &mut Window, cx: &mut App| {
        // The first cell names the row, so it heads the dialog once rather than repeating as a field.
        let title = pairs[0].1.clone();
        let rest = pairs[1..].to_vec();
        window.open_dialog(cx, move |dialog, w, cx| {
            dialog.centered().width(detail_width(w)).title(title.clone()).child(fields("row-details", &rest, cx))
        });
    }))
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
