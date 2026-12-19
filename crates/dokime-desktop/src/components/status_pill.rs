// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::Sizable;
use component::tag::{Tag, TagVariant};
use gpui_kit::*;
pub fn status_pill(label: impl Into<SharedString>, tone: TagVariant) -> Tag {
    Tag::new().with_variant(tone).rounded_full().small().child(label.into())
}
