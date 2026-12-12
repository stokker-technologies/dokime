/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Executions Import

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs::File;

// Third Party Imports
use harmos_protocol::model::{FileMetadata, FileReference};

// Local Imports
use crate::host::content::transfer::read_temporary;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::ExecutionsImportRequest;
use dokime_protocol::host::ExecutionsImportResponse;
use dokime_storage::ImportedArtifact;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Executions/Import";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: ExecutionsImportRequest) -> Result<ExecutionsImportResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        if request.request_id.is_empty() {
            return Err(Error::Invalid("Import Execution: Supply a Nonempty Request ID".into()));
        }
        let archive = request.archive.ok_or_else(|| Error::Invalid("Import Execution: Select an Evidence Archive".into()))?;
        crate::host::files::transfer::authorize(context, &archive)?;
        // The Host Settles an Admitted Import After a Caller's Deadline Drops Its Receiver, Unless It Stops.
        let (owned, request_id) = (context.clone(), request.request_id.clone());
        let receiver = crate::host::stoppable_work(context, "Import Execution", async move { import(&owned, archive, &request_id).await })?;
        let execution = receiver.await.map_err(|_| Error::Cancelled("Import Execution: Reconnect After the Host Stops".into()))??;
        context.host.signal_change();
        Ok(ExecutionsImportResponse {
            execution: Some(crate::host::execution_state::detail(context, &execution).await?),
            receipt: Some(crate::host::views::receipt(context, &request.request_id)?),
        })
    })
    .await
}

/* === Private Functions === */

/// Stage the Archive, Store Its Sealed Execution, Then Republish Its Artifacts; a Replay Finishes an Interrupted Import.
async fn import(context: &Context, archive: FileReference, request_id: &str) -> Result<String> {
    let staged = crate::host::evidence::archive::native_file(context, archive, None).await?;
    let file = File::open(&staged.path).map_err(|source| Error::Invalid(format!("Import Execution: Open Its Staged Archive: {source}")))?;
    let imported_at = crate::host::projection::timestamp(context.host.now_ns());
    let imported = context.host.store().import_execution(file, imported_at).await?;
    for artifact in imported.artifacts {
        restore(context, artifact, request_id).await?;
    }
    Ok(imported.execution)
}

/// Republish One Artifact's File in Its Scope Under a Fresh Identity, Then Record the Artifact Over It.
async fn restore(context: &Context, artifact: ImportedArtifact, request_id: &str) -> Result<()> {
    let ImportedArtifact { stored, file } = artifact;
    let artifact = stored.artifact.clone().ok_or_else(|| Error::Invalid("Import Execution: Restore Each Artifact's Metadata".into()))?;
    if crate::host::content::artifact_recorded(context, &artifact.artifact_id).await? {
        return Ok(());
    }
    let scope = artifact.scope.as_ref().ok_or_else(|| Error::Invalid("Import Execution: Restore Each Artifact's Scope".into()))?;
    let (file, length, digest) = crate::host::content::transfer::temporary(file)?;
    // File Identities Are Host-Local and Never Reused, So the Import Request Names the Republished File.
    let request_id = format!("{request_id}/{}", artifact.artifact_id);
    let media_type = stored.request.as_ref().and_then(|request| request.file.as_ref()).and_then(|file| file.metadata.as_ref());
    let metadata = FileMetadata {
        id: format!("imported/{request_id}"),
        scope: Some(crate::host::content::artifact_scope(scope)?.to_string()),
        media_type: media_type.map(|metadata| metadata.media_type.clone()).or(artifact.content_type.clone()).unwrap_or_default(),
        expected_length: Some(length),
        expected_sha256: Some(
            (0..digest.len()).step_by(2).map(|at| u8::from_str_radix(&digest[at..at + 2], 16).unwrap_or_default()).collect(),
        ),
    };
    let reference = crate::host::files::transfer::publication(
        context,
        "Import Execution",
        &request_id,
        metadata,
        |offset, data| read_temporary(&file, offset, data),
        || false,
    )
    .await?;
    crate::host::content::restore_artifact(context, stored, reference, &request_id).await
}

/* === Tests === */

crate::native::unary!(ExecutionsImportRequest, ExecutionsImportResponse, context, "dokime.host.v1", "Executions", "Import");
