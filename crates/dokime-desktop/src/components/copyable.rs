// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, Icon, Sizable, tooltip::Tooltip};
use gpui_kit::{assets::IconName, base::TestSupportExt, prelude::FluentBuilder, *};
use std::time::Duration;

/// A name or value longer than this may be cut off in its row, so hovering shows it in full.
const LONG: usize = 24;
/// How long "Copied" stays.
const SHOWN: Duration = Duration::from_millis(1200);

/// A row with a value that a click, or Enter while it has the keyboard, copies in full. "Copied"
/// then shows for a moment in the place of the tooltip with the full text.
#[derive(IntoElement)]
pub struct Copyable {
    pub row: Stateful<Div>,
    pub id: ElementId,
    pub label: SharedString,
    pub value: SharedString,
    /// The row's other values that a narrow column may cut off; hovering shows them in full too.
    pub figures: Vec<SharedString>,
}

struct Said {
    focus: FocusHandle,
    /// Where "Copied" shows, while it does.
    note: Option<(Point<Pixels>, AnyView)>,
    hide: Task<()>,
}

impl RenderOnce for Copyable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let said = window.use_keyed_state(self.id.clone(), cx, |_, cx| Said {
            focus: cx.focus_handle().tab_stop(true),
            note: None,
            hide: Task::ready(()),
        });
        let (focus, note) = said.read_with(cx, |said, _| (said.focus.clone(), said.note.clone()));
        let reached = focus.is_focused(window) && window.last_input_was_keyboard();
        let theme = cx.theme();
        let hover = theme.table_hover;
        let group = SharedString::from(format!("copyable-{}", self.id));
        let icon = div()
            .absolute()
            .right_1()
            .top_0()
            .bottom_0()
            .flex()
            .items_center()
            .when(!reached, |icon| icon.invisible().group_hover(group.clone(), |icon| icon.visible()))
            .child(div().p_0p5().rounded(theme.radius).bg(theme.popover).child(Icon::new(IconName::Copy).xsmall()));
        let full = full(&self.label, &self.value, &self.figures);
        let value = self.value;
        self.row
            .test_support()
            .track_focus(&focus)
            .relative()
            .group(group)
            .aria_label(format!("Copy {value}"))
            .cursor_pointer()
            .hover(|row| row.bg(hover))
            .when(reached, |row| row.bg(hover))
            .when(note.is_none() && !full.is_empty(), |row| row.tooltip(move |window, cx| Tooltip::new(full.clone()).build(window, cx)))
            .on_click(move |event, window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
                let note = (event.position(), Tooltip::new("Copied").build(window, cx));
                said.update(cx, |said, cx| {
                    said.note = Some(note);
                    said.hide = cx.spawn(async move |said, cx| {
                        cx.background_executor().timer(SHOWN).await;
                        let _ = said.update(cx, |said, cx| {
                            said.note = None;
                            cx.notify();
                        });
                    });
                    cx.notify();
                });
            })
            .child(icon)
            .children(note.map(|(at, note)| {
                let note = div().id("copied").aria_label("Copied").test_support().child(note);
                deferred(anchored().position(at).snap_to_window().child(note))
            }))
    }
}

/// What hovering a row shows: every text of it that its columns may cut off.
fn full(label: &SharedString, value: &SharedString, figures: &[SharedString]) -> String {
    [label, value]
        .into_iter()
        .filter(|text| text.chars().count() > LONG || text.contains('\n'))
        .chain(figures.iter().filter(|figure| figure.chars().count() <= LONG || *figure != value))
        .map(|text| text.as_ref())
        .collect::<Vec<&str>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{SHOWN, full};
    use crate::{
        components::{Cell, Column, CompactTable, Row, Width, compact_table::figures},
        testing::{act, open},
    };
    use dokime_presentation::quantity::Quantity;
    use gpui_kit::{App, ClipboardItem, Context, IntoElement, Render, TestAppContext, Window, test::TestWindowExt};

    const VALUE: &str = "A value that is much longer than the narrow column which cuts it off";

    struct Table;

    impl Render for Table {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let column = |label: &'static str| Column {
                label: label.into(),
                width: Width::Rems(6.),
            };
            CompactTable {
                id: "table".into(),
                selected: None,
                columns: vec![column("Name"), column("Value")],
                rows: vec![Row {
                    cells: vec![Cell::Text("Serial".into()), Cell::Text(VALUE.into())],
                    open: None,
                }],
            }
            .render(cx)
        }
    }

    #[test]
    fn hovering_shows_every_digit_of_a_figure_its_column_rounds_or_cuts() {
        let cells =
            [Cell::Text("Ripple".into()), Cell::Value(Quantity::new("0.1234567890123456", "V")), Cell::Value(Quantity::new("12.5", "V"))];
        let shown = figures(&cells);
        assert_eq!(full(&"Ripple".into(), &"12.5 V".into(), &shown), "0.1234567890123456 V");
    }

    #[gpui_kit::test]
    fn a_click_or_enter_copies_the_full_value_and_says_so(cx: &mut TestAppContext) {
        let (window, _) = open(cx, |_, _| Table);
        let copy = |cx: &mut TestAppContext, how: fn(&mut Window, &mut App)| {
            act(window, cx, |w, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string("Before".into()));
                assert!(w.try_find("copied").is_none());
                how(w, cx);
            });
            act(window, cx, |w, cx| {
                assert_eq!(cx.read_from_clipboard().unwrap().text().unwrap(), VALUE);
                assert!(w.find("copied").visible());
            });
            cx.background_executor.advance_clock(SHOWN);
            act(window, cx, |w, _| assert!(w.try_find("copied").is_none()));
        };
        copy(cx, |w, cx| w.click(("row", 0usize), cx));
        // The click left the keyboard on the row.
        copy(cx, |w, cx| w.press("enter", cx));
    }
}
