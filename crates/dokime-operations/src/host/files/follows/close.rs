/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Close File Follow

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::host::Context;
use crate::{Error, Result};
use dokime_protocol::host::files::{FollowsCloseRequest, FollowsCloseResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Follows/Close";

/* === Macros === */

crate::native::unary!(FollowsCloseRequest, FollowsCloseResponse, context, "dokime.host.v1.files", "Follows", "Close");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(_: &Context, _: FollowsCloseRequest) -> Result<FollowsCloseResponse> {
    Err(Error::Unimplemented(format!("{ID}: Run a Host Release That Implements File Follows")))
}

/* === Private Functions === */

/* === Tests === */
