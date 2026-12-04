/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Copy Source Files

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::engine::{Capture, Mode};
use crate::Result;
use crate::host::Context;
use dokime_protocol::host::files::{CapturesCopyRequest, CapturesCopyResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Captures/Copy";

/* === Macros === */

crate::native::unary!(CapturesCopyRequest, CapturesCopyResponse, context, "dokime.host.v1.files", "Captures", "Copy");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Copies Each Selected File Once, Whole, as a Complete Artifact of the Caller's Execution.
pub async fn handle(context: &Context, request: CapturesCopyRequest) -> Result<CapturesCopyResponse> {
    let capture = Capture::open(context, ID, request.source, request.output, Mode::Copy).await?;
    capture.copy().await
}

/* === Private Functions === */

/* === Tests === */
