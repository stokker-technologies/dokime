/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Mirror Source Files

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::engine::{Capture, Mode};
use crate::Result;
use crate::host::Context;
use dokime_protocol::host::files::{CapturesMirrorRequest, CapturesMirrorResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Captures/Mirror";

/* === Macros === */

crate::native::unary!(CapturesMirrorRequest, CapturesMirrorResponse, context, "dokime.host.v1.files", "Captures", "Mirror");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Copies the Current Selection, Then Every New or Changed File Whole Each Interval Until Stopped, Keeping One Artifact per
/// File That Holds Its Latest Version.
pub async fn handle(context: &Context, request: CapturesMirrorRequest) -> Result<CapturesMirrorResponse> {
    let interval = super::interval(ID, request.interval_ms)?;
    let capture = Capture::open(context, ID, request.source, request.output, Mode::Mirror).await?;
    let capture_id = context.captures.launch(context, ID, capture, interval)?;
    Ok(CapturesMirrorResponse { capture_id })
}

/* === Private Functions === */

/* === Tests === */
