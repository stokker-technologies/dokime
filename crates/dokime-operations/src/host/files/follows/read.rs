/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Read File Follow

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::host::Context;
use crate::{Error, Result};
use dokime_protocol::host::files::{FollowsReadRequest, FollowsReadResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Follows/Read";

/* === Macros === */

crate::native::unary!(FollowsReadRequest, FollowsReadResponse, context, "dokime.host.v1.files", "Follows", "Read");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(_: &Context, _: FollowsReadRequest) -> Result<FollowsReadResponse> {
    Err(Error::Unimplemented(format!("{ID}: Run a Host Release That Implements File Follows")))
}

/* === Private Functions === */

/* === Tests === */
