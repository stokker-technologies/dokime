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
use crate::host::Context;
use crate::{Error, Result};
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

pub async fn handle(_: &Context, _: CapturesMirrorRequest) -> Result<CapturesMirrorResponse> {
    Err(Error::Unimplemented(format!("{ID}: Run a Host Release That Implements File Captures")))
}

/* === Private Functions === */

/* === Tests === */
