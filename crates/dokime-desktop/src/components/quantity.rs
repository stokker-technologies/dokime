// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::ActiveTheme;
use dokime_presentation::quantity::Quantity;
use gpui_kit::*;

/// A value with its unit muted after it, both in the font and size around them. Its digits are all
/// equally wide, so values in a column line up and live ones do not jitter.
pub fn quantity(value: &Quantity, cx: &App) -> Div {
    let mut text = String::new();
    let mut units = vec![];
    for span in value.spans() {
        let start = text.len();
        text.push_str(&span.text);
        if span.unit {
            let muted = HighlightStyle {
                color: Some(cx.theme().muted_foreground),
                ..Default::default()
            };
            units.push((start..text.len(), muted));
        }
    }
    let tabular = FontFeatureTag::new(*b"tnum").map(|tag| (tag, 1));
    div().min_w_0().truncate().font_features(FontFeatures::new(tabular)).child(StyledText::new(text).with_highlights(units))
}
