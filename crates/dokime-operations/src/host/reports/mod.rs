/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

mod capture;
pub mod create;

/* === Re-Exports === */

pub use capture::embedded;

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use dokime_protocol::host::ReportsCreateResponse;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Cycle's Current Report, the Digest of the Executions and Cycle It Captured, and the Report It Replaced.
#[derive(Clone, PartialEq, Message)]
pub(crate) struct CycleReport {
    #[prost(bytes = "vec", tag = "1")]
    digest: Vec<u8>,

    #[prost(message, optional, tag = "2")]
    response: Option<ReportsCreateResponse>,

    /// Released When This Report Is Replaced, So a Download Started From It Still Finishes.
    #[prost(message, optional, tag = "3")]
    previous: Option<harmos_protocol::model::FileReference>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
pub(crate) fn round_trip(capture: &dokime_protocol::host::ReportCapture) -> dokime_protocol::host::ReportCapture {
    let data = capture::encode(capture).unwrap();
    embedded(format!(r#"<script id="hub-report-data">{data}</script>"#).as_bytes()).unwrap()
}
