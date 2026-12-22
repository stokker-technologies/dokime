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
        let full = [&self.label, &self.value]
            .into_iter()
            .filter(|text| text.chars().count() > LONG || text.contains('\n'))
            .map(|text| text.as_ref())
            .collect::<Vec<&str>>()
            .join("\n");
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
            .children(note.map(|(at, note)| deferred(anchored().position(at).snap_to_window().child(note))))
    }
}
