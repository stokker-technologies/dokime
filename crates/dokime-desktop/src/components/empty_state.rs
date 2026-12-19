// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::*;

use component::empty::*;
pub fn empty_state(title: impl Into<SharedString>, description: impl Into<SharedString>) -> impl IntoElement {
    component::empty::Empty::new().header(
        EmptyHeader::new().title(EmptyTitle::new().child(title.into())).description(EmptyDescription::new().child(description.into())),
    )
}
