// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***
use gpui_kit::{
    component::{Sizable, tag::Tag},
    *,
};

pub fn pill(text: impl Into<SharedString>) -> Tag {
    Tag::secondary().small().child(text.into())
}
