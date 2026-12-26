/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stream Source Files

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::engine::{Capture, Mode};
use crate::Result;
use crate::host::Context;
use dokime_protocol::host::files::{CapturesStreamRequest, CapturesStreamResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Captures/Stream";

/* === Macros === */

crate::native::unary!(CapturesStreamRequest, CapturesStreamResponse, context, "dokime.host.v1.files", "Captures", "Stream");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Appends Every Selected File's New Bytes to One Growing Artifact per File Each Interval Until Stopped.
pub async fn handle(context: &Context, request: CapturesStreamRequest) -> Result<CapturesStreamResponse> {
    let interval = super::interval(ID, request.interval_ms)?;
    let capture = Capture::open(context, ID, request.source, request.output, Mode::Stream).await?;
    let capture_id = context.captures.launch(context, ID, capture, interval)?;
    Ok(CapturesStreamResponse { capture_id })
}

/* === Private Functions === */

/* === Tests === */
