// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Client-only reader for the capture embedded by Reports.Create.

use dokime_protocol::host::ReportCapture;
use prost::Message;

#[cfg(target_arch = "wasm32")]
mod canvas;
#[cfg(target_arch = "wasm32")]
mod view;

pub fn decode(bytes: &[u8]) -> Result<ReportCapture, &'static str> {
    ReportCapture::decode(bytes).map_err(|_| "Invalid Report Capture")
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() -> Result<(), wasm_bindgen::JsValue> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use leptos::prelude::*;
    let data = document().get_element_by_id("hub-report-data").ok_or("Missing Report Data")?;
    let bytes = STANDARD.decode(data.text_content().unwrap_or_default().trim()).map_err(|_| "Missing or Invalid Report Data")?;
    data.remove();
    // The capture is immutable and shared by all views for the lifetime of the page.
    let capture = Box::leak(Box::new(decode(&bytes)?));
    drop(bytes);
    let report = Box::leak(Box::new(dokime_presentation::report::Report::open(capture)?));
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
