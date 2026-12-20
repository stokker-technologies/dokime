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

/// A quiet empty or loading line, centred in the space a table or list would fill: the app's
/// counterpart of the report's `.empty`.
pub fn empty_line(text: &str, cx: &App) -> impl IntoElement + use<> {
    use component::ActiveTheme as _;
    use gpui_kit::base::TestTextExt as _;
    let text = SharedString::from(text.to_owned());
    div().w_full().py_8().text_center().text_sm().text_color(cx.theme().muted_foreground).child(text.clone()).test_text(text)
}
