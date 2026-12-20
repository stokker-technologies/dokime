// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Layouts that follow the space they are given rather than the window, so a sidebar, the
//! console or a split pane narrows them the same way a smaller window does.

use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

/// The width an area was last laid out at, shared between a view and the probe inside it.
#[derive(Clone, Default)]
pub struct ContentWidth(Rc<Cell<Pixels>>);

impl ContentWidth {
    /// The last measured width, or the window's width before the first layout.
    pub fn get(&self, window: &Window) -> Pixels {
        let width = self.0.get();
        if width > px(0.) { width } else { window.viewport_size().width }
    }

    /// A layer filling its (relatively positioned) parent that measures it and redraws `view`
    /// when the width changes.
    pub fn probe(&self, view: EntityId) -> impl IntoElement {
        let width = self.0.clone();
        canvas(
            move |bounds, _, cx| {
                if (width.get() - bounds.size.width).abs() >= px(1.) {
                    width.set(bounds.size.width);
                    cx.notify(view);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
