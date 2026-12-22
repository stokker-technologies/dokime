/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Content Artifacts Move

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::content::{ArtifactsMoveRequest, ArtifactsMoveResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.content.Artifacts/Move";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: ArtifactsMoveRequest) -> Result<ArtifactsMoveResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        if request.request_id.is_empty() {
            return Err(Error::Invalid("Move Artifact: Supply a Request ID".into()));
        }
        if request.filename.contains('\\') || request.filename.split('/').any(|part| matches!(part.trim(), "" | "." | "..")) {
            return Err(Error::Invalid("Move Artifact: Name Its Folders and File, Separated by /".into()));
        }
        let _guard = context.administration.lock().await;
        crate::host::content::move_artifact(context, request).await
    })
    .await
}

/* === Private Functions === */

crate::native::unary!(ArtifactsMoveRequest, ArtifactsMoveResponse, context, "dokime.host.v1.content", "Artifacts", "Move");

/* === Tests === */
