// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::ActiveTheme;
use gpui_kit::*;

/// Preformatted text: file contents, log lines, paths and error details. A size below the text
/// around it, and it follows the app's text size.
pub fn code(cx: &App) -> Div {
    div().font_family(cx.theme().mono_font_family.clone()).text_size(cx.theme().mono_font_size).line_height(code_line(cx))
}

/// The height of one [`code`] line, on a whole pixel so every line sits the same.
pub fn code_line(cx: &App) -> Pixels {
    (cx.theme().mono_font_size * (16. / 11.)).round()
}
