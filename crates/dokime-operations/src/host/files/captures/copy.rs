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
use crate::host::Context;
use crate::{Error, Result};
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

pub async fn handle(_: &Context, _: CapturesCopyRequest) -> Result<CapturesCopyResponse> {
    Err(Error::Unimplemented(format!("{ID}: Run a Host Release That Implements File Captures")))
}

/* === Private Functions === */

/* === Tests === */
