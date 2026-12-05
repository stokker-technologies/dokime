/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Open File Follow

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::Result;
use crate::host::Context;
use dokime_protocol::host::files::{FollowsOpenRequest, FollowsOpenResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Follows/Open";

/* === Macros === */

crate::native::unary!(FollowsOpenRequest, FollowsOpenResponse, owner, "dokime.host.v1.files", "Follows", "Open");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Opens a Follow Owned by the Calling Plugin; Its First Read Returns Bytes Written After This Open.
pub async fn handle(context: &Context, plugin: &str, request: FollowsOpenRequest) -> Result<FollowsOpenResponse> {
    Ok(FollowsOpenResponse {
        follow_id: context.follows.start(ID, plugin, request.source).await?,
    })
}

/* === Private Functions === */

/* === Tests === */
