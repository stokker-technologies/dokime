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
use crate::Result;
use crate::host::Context;
use dokime_protocol::host::files::{FollowsReadRequest, FollowsReadResponse};

/* === Constants === */

/// Reply Bytes Kept for Paths and Framing; File Bytes Share the Rest of One Message.
const FRAMING_BYTES: usize = 64 * 1024;

pub const ID: &str = "dokime.host.v1.files.Follows/Read";

/* === Macros === */

crate::native::unary!(FollowsReadRequest, FollowsReadResponse, owner, "dokime.host.v1.files", "Follows", "Read");

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Bytes Every Followed File Gained Since the Previous Read, Within One Reply Message.
pub async fn handle(context: &Context, plugin: &str, request: FollowsReadRequest) -> Result<FollowsReadResponse> {
    let budget = context.settings.message_bytes.saturating_sub(FRAMING_BYTES);
    Ok(FollowsReadResponse {
        chunks: context.follows.take(ID, plugin, request.follow_id, budget).await?,
    })
}

/* === Private Functions === */

/* === Tests === */
