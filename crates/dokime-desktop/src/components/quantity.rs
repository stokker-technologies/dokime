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
/// equally wide, so values in a column line up and live ones do not jitter. Cut off where it does
/// not fit.
pub fn quantity(value: &Quantity, cx: &App) -> Div {
    whole_quantity(value, cx).truncate()
}

/// A [`quantity`] that wraps instead, for where a value is read in full.
pub fn whole_quantity(value: &Quantity, cx: &App) -> Div {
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
    let tabular = FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
    div().min_w_0().font_features(tabular).child(StyledText::new(text).with_highlights(units))
}
