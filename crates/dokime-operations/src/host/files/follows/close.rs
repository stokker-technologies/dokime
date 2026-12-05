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
use crate::Result;
use crate::host::Context;
use dokime_protocol::host::files::{FollowsCloseRequest, FollowsCloseResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Follows/Close";

/* === Macros === */

crate::native::unary!(FollowsCloseRequest, FollowsCloseResponse, owner, "dokime.host.v1.files", "Follows", "Close");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Closes a Follow the Calling Plugin Opened.
pub async fn handle(context: &Context, plugin: &str, request: FollowsCloseRequest) -> Result<FollowsCloseResponse> {
    context.follows.end(ID, plugin, request.follow_id)?;
    Ok(FollowsCloseResponse {})
}

/* === Private Functions === */

/* === Tests === */
