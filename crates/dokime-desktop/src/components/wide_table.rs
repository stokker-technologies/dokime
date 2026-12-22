// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::scroll::{Scrollbar, ScrollbarAxis};
use gpui_kit::{prelude::FluentBuilder, *};

/// The strip a horizontal scrollbar gets for itself: as tall as the bar with its insets.
pub const STRIP: Pixels = px(16.);

/// A table that scrolls sideways once it has less than `width`. Its scrollbar then has a strip of
/// its own below the last row; a table that fits takes no extra space.
#[derive(IntoElement)]
pub struct WideTable {
    pub id: SharedString,
    pub width: Rems,
    pub table: AnyElement,
}

#[derive(Default)]
struct Scroll {
    handle: ScrollHandle,
    overflows: bool,
}

impl RenderOnce for WideTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = window.use_keyed_state(self.id.clone(), cx, |_, _| Scroll::default());
        let (handle, overflows) = scroll.read_with(cx, |scroll, _| (scroll.handle.clone(), scroll.overflows));
        // Whether the table fits is known only once it is laid out; a change draws the next frame.
        let measured = handle.clone();
        let measure = canvas(
            move |_, _, cx| {
                let now = measured.max_offset().x > px(0.5);
                if now != overflows {
                    cx.defer(move |cx| {
                        scroll.update(cx, |scroll, cx| {
                            scroll.overflows = now;
                            cx.notify()
                        })
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_0();
        div()
            .relative()
            .w_full()
            .min_w_0()
            .when(overflows, |table| table.pb(STRIP))
            .child(
                div()
                    .id(self.id)
                    .w_full()
                    .overflow_x_scroll()
                    // The wheel still scrolls the page while the pointer is over the table.
                    .restrict_scroll_to_axis()
                    .track_scroll(&handle)
                    .child(div().min_w(self.width).child(self.table)),
            )
            .child(measure)
            .when(overflows, |table| {
                let bar = Scrollbar::new(&handle).axis(ScrollbarAxis::Horizontal).viewport_from_layout();
                table.child(div().absolute().left_0().right_0().bottom_0().h(STRIP).child(bar))
            })
    }
}
