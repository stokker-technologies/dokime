// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::Sizable;
use component::tag::Tag;
use gpui_kit::*;
pub fn badge(label: impl Into<SharedString>) -> Tag {
    Tag::secondary().small().child(label.into())
}
