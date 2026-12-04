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
use crate::host::Context;
use crate::{Error, Result};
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

pub async fn handle(_: &Context, _: CapturesStreamRequest) -> Result<CapturesStreamResponse> {
    Err(Error::Unimplemented(format!("{ID}: Run a Host Release That Implements File Captures")))
}

/* === Private Functions === */

/* === Tests === */
