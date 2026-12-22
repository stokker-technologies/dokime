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
use dokime_storage::is_relative_path;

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
        // A File Keeps Whatever Name It Has; Its Folders Must Survive an Export.
        let (folder, file) = request.filename.rsplit_once('/').unwrap_or(("", &request.filename));
        if matches!(file.trim(), "" | "." | "..") || file.contains('\\') || request.filename.contains('/') && !is_relative_path(folder) {
            return Err(Error::Invalid(
                "Move Artifact: Name Its Folders and File, Separated by /, With Folder Names Every System Allows".into(),
            ));
        }
        let _guard = context.administration.lock().await;
        crate::host::content::move_artifact(context, request).await
    })
    .await
}

/* === Private Functions === */

crate::native::unary!(ArtifactsMoveRequest, ArtifactsMoveResponse, context, "dokime.host.v1.content", "Artifacts", "Move");

/* === Tests === */
