// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::*;

pub fn markdown(id: impl Into<ElementId>, source: impl Into<SharedString>) -> component::text::TextView {
    component::text::TextView::markdown(id, source)
}
