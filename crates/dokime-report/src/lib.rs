// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Offline report capture format and browser reader.

use dokime_protocol::host::ReportCapture;
use prost::Message;

#[cfg(target_arch = "wasm32")]
mod canvas;
#[cfg(any(test, target_arch = "wasm32"))]
mod detail;
#[cfg(target_arch = "wasm32")]
mod view;
pub mod zoom;

pub fn decode(bytes: &[u8]) -> Result<ReportCapture, &'static str> {
    ReportCapture::decode(bytes).map_err(|_| "Invalid Report Capture")
}

// Canvas text must be painted only after the embedded faces have loaded.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn load_fonts() -> Result<js_sys::Promise, wasm_bindgen::JsValue> {
    let fonts = leptos::prelude::document().fonts();
    let pending = js_sys::Array::new();
    let add = |family: &str, weight: &str, latin: &[u8], greek: &[u8]| -> Result<(), wasm_bindgen::JsValue> {
        for (bytes, range) in [(latin, "U+0-36F,U+400-10FFFF"), (greek, "U+370-3FF")] {
            let face = web_sys::FontFace::new_with_u8_array(family, bytes)?;
            face.set_weight(weight);
            face.set_unicode_range(range);
            fonts.add(&face)?;
            pending.push(face.load()?.as_ref());
        }
        Ok(())
    };
    // Greek subsets from @fontsource-variable 5.3.1 complement the shared Latin faces.
    add(
        "Roboto",
        "100 900",
        include_bytes!("../../../assets/organization/fonts/roboto-latin-wght-normal.woff2"),
        include_bytes!("../fonts/roboto-greek-wght-normal.woff2"),
    )?;
    add(
        "Roboto Slab",
        "100 900",
        include_bytes!("../../../assets/organization/fonts/roboto-slab-latin-wght-normal.woff2"),
        include_bytes!("../fonts/roboto-slab-greek-wght-normal.woff2"),
    )?;
    add(
        "Roboto Mono",
        "100 700",
        include_bytes!("../../../assets/organization/fonts/roboto-mono-latin-wght-normal.woff2"),
        include_bytes!("../fonts/roboto-mono-greek-wght-normal.woff2"),
    )?;
    Ok(js_sys::Promise::all(&pending))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn open_report(bytes: &[u8]) -> Result<(), wasm_bindgen::JsValue> {
    use leptos::prelude::*;
    // The capture is immutable and shared by all views for the lifetime of the page.
    let capture = Box::leak(Box::new(decode(bytes)?));
    let report = Box::leak(Box::new(dokime_presentation::report::Report::open(capture)?));
    document().get_element_by_id("theme").unwrap().set_text_content(Some(concat!(
        "/*",
        include_str!("../../../assets/organization/fonts/roboto-LICENSE.txt"),
        include_str!("../../../assets/organization/fonts/roboto-mono-LICENSE.txt"),
        include_str!("../../../assets/organization/fonts/roboto-slab-LICENSE.txt"),
        "*/",
        include_str!("../../../assets/organization/theme/base.css"),
        include_str!("../../../assets/organization/theme/light.css"),
        include_str!("../../../assets/organization/theme/dark.css"),
        include_str!("../report.css"),
    )));
    document().get_element_by_id("status").unwrap().remove();
    leptos::mount::mount_to_body(move || view::app(report));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::{
        host::*,
        model::{Value, value::Kind},
    };
    #[test]
    fn native_capture_preserves_exact_parameter_values() {
        let exact = 9_007_199_254_740_993;
        let capture = ReportCapture {
            executions: vec![ReportExecution {
                inputs: Some(ExecutionsParametersResponse {
                    parameters: vec![MaterializedParameter {
                        name: "counter".into(),
                        value: Some(Value { kind: Some(Kind::UnsignedInteger(exact)) }),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(decode(&capture.encode_to_vec()).unwrap(), capture);
        assert!(decode(&[0x80]).is_err());
    }
}
