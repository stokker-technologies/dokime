// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::WindowExt;
use component::button::ButtonVariant;
use gpui_kit::*;
pub struct Confirm {
    pub title: SharedString,
    pub description: SharedString,
    pub action: SharedString,
    pub destructive: bool,
}
impl Confirm {
    pub fn open(self, window: &mut Window, cx: &mut App, accept: impl Fn(&mut Window, &mut App) + 'static) {
        let accept = std::rc::Rc::new(accept);
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let accept = accept.clone();
            dialog
                .confirm()
                .centered()
                .title(self.title.clone())
                .description(self.description.clone())
                .ok_text(self.action.clone())
                .cancel_text("Cancel")
                .ok_variant(if self.destructive { ButtonVariant::Danger } else { ButtonVariant::Primary })
                .on_ok(move |_, window, cx| {
                    accept(window, cx);
                    true
                })
        });
    }
}
