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
    spans(value, cx, |figure| figure.truncate())
}

/// A [`quantity`] that wraps instead, for where a value is read in full.
pub fn whole_quantity(value: &Quantity, cx: &App) -> Div {
    spans(value, cx, |figure| figure).flex_wrap()
}

/// Every span is a text of its own: the colour of a highlight within one text is not painted.
fn spans(value: &Quantity, cx: &App, figure: impl Fn(Div) -> Div) -> Div {
    let tabular = FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
    div().flex().min_w_0().font_features(tabular).children(value.spans().iter().map(|span| {
        let text = div().child(span.text.clone());
        if span.unit { text.flex_none().text_color(cx.theme().muted_foreground) } else { figure(text.min_w_0()) }
    }))
}
