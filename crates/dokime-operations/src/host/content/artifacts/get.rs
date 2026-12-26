/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Content Artifacts Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::content::ArtifactsGetRequest;
use dokime_protocol::host::content::ArtifactsGetResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.content.Artifacts/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// An Artifact as It Is Now, Without Retaining a View; Internal Readers Like Report Capture Use It.
pub(crate) async fn current(context: &Context, name: &str) -> Result<ArtifactsGetResponse> {
    let stored = crate::host::content::artifact(context, name).await?;
    let reply = ArtifactsGetResponse {
        metadata: stored.artifact,
        file: stored.request.and_then(|request| request.file),
        upload: stored.upload,
        ..Default::default()
    };
    Ok(live(context, reply).await)
}

pub async fn handle(context: &Context, request: ArtifactsGetRequest) -> Result<ArtifactsGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        let stored = crate::host::content::artifact(context, &request.name).await?;
        let selected = stored
            .request
            .as_ref()
            .and_then(|request| request.scope.as_ref())
            .ok_or_else(|| Error::Precondition("Get Artifact: Restore Its Evidence Binding".into()))?;
        let scope = crate::host::content::artifact_scope(selected)?;
        let (mut reply, cut) =
            crate::host::views::read(context, scope, &format!("artifact/{}", request.name), request.at.as_ref(), async {
                Ok(ArtifactsGetResponse {
                    metadata: stored.artifact,
                    file: stored.request.and_then(|request| request.file),
                    upload: stored.upload,
                    ..Default::default()
                })
            })
            .await?;
        reply.resolved_at = Some(cut);
        Ok(live(context, reply).await)
    })
    .await
}

/* === Private Functions === */

/// A Growing Artifact Reports Its Upload as It Is Now, So Files.Watch Follows Its Live Bytes.
async fn live(context: &Context, mut reply: ArtifactsGetResponse) -> ArtifactsGetResponse {
    if let Some(upload) = reply.upload.as_mut()
        && let Ok(live) = crate::host::content::growing::live(context, upload).await
    {
        if let Some(metadata) = reply.metadata.as_mut() {
            metadata.size_bytes = live.accepted_length;
        }
        *upload = live;
    }
    reply
}

/* === Tests === */

crate::native::unary!(ArtifactsGetRequest, ArtifactsGetResponse, context, "dokime.host.v1.content", "Artifacts", "Get");
