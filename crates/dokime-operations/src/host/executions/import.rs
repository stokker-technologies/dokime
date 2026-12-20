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
use std::io::{Read, Seek};

// Third Party Imports
use harmos_protocol::model::{FileMetadata, FileReference};

// Local Imports
use crate::host::files::transfer::{NativeReader, Production};
use crate::{Error, Result, host::Context};
use dokime_protocol::host::ExecutionsImportRequest;
use dokime_protocol::host::ExecutionsImportResponse;
use dokime_storage::persisted::Scope;
use dokime_storage::{Imported, ImportedArtifact};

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
        crate::host::files::transfer::authorize(context, &archive, false)?;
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

/// Store the Archive's Sealed Execution, Read Straight From Its Native File, Then Republish Its Artifacts.
async fn import(context: &Context, archive: FileReference, request_id: &str) -> Result<String> {
    import_from(context, NativeReader::new(context, archive, None)?, request_id).await
}

/// Store the Sealed Execution an Archive Holds, Read Straight From `reader`, Then Republish Its Artifacts and Notes.
///
/// A new copy seals only as the last step; any failure before then discards it, so a partial copy never reads as sealed.
pub(crate) async fn import_from<R: Read + Seek + Send>(context: &Context, reader: R, request_id: &str) -> Result<String> {
    let imported_at = crate::host::projection::timestamp(context.host.now_ns());
    let _admitted = context.imports.lock().await;
    // Republished Files Take Fresh Identities per Attempt, So a Retry Never Replays a Discarded Attempt's Writes.
    let attempt = format!("{request_id}/{}", uuid::Uuid::now_v7());
    let restored = match context.host.store().import_execution(reader, imported_at).await {
        Ok(mut imported) => restore_all(context, &mut imported, &attempt).await.map(|()| imported),
        Err(source) => Err(source.into()),
    };
    let sealed = restored.and_then(|imported| {
        if let Some(at) = imported.seal {
            context.host.store().seal(&imported.execution, at)?;
        }
        Ok(imported.execution)
    });
    if let Err(cause) = &sealed
        && let Err(discard) = discard_interrupted(context).await
    {
        // Startup Discards It Again; the Import's Own Failure Is the One to Report.
        tracing::warn!(%cause, %discard, "Discard Failed Import");
    }
    sealed
}

/// Remove Every Import a Failure or Restart Interrupted, So Its Archive Imports Again From the Start.
pub async fn discard_interrupted(context: &Context) -> Result<()> {
    for execution in context.host.store().interrupted_imports()? {
        // The Content Goes First, So a Discard the Host Interrupts Is Found and Finished Again.
        let request_id = format!("discard-import/{execution}/{}", uuid::Uuid::now_v7());
        crate::host::storage::delete_scope(context, Scope::Execution(&execution), "Discard Interrupted Import", &request_id).await?;
        context.host.store().discard_import(&execution)?;
        tracing::warn!(%execution, "Interrupted Import Discarded");
    }
    Ok(())
}

/// Republish Every Artifact Not Yet Recorded Here, Then Restore the Notes.
async fn restore_all<R: Read + Seek>(context: &Context, imported: &mut Imported<R>, request_id: &str) -> Result<()> {
    for artifact in imported.artifacts.clone() {
        if crate::host::content::artifact_recorded(context, artifact.stored.artifact.as_ref().map_or("", |artifact| &artifact.artifact_id))
            .await?
        {
            continue;
        }
        restore(context, imported, artifact, request_id).await?;
    }
    for note in &imported.notes {
        crate::host::evidence::notes::restore(context, note).await?;
    }
    Ok(())
}

/// Republish One Artifact's File in Its Scope Under a Fresh Identity, Then Record the Artifact Over It.
async fn restore<R: Read + Seek>(
    context: &Context, imported: &mut Imported<R>, artifact: ImportedArtifact, request_id: &str,
) -> Result<()> {
    let metadata =
        artifact.stored.artifact.clone().ok_or_else(|| Error::Invalid("Import Execution: Restore Each Artifact's Metadata".into()))?;
    let scope = metadata.scope.as_ref().ok_or_else(|| Error::Invalid("Import Execution: Restore Each Artifact's Scope".into()))?;
    // File Identities Are Host-Local and Never Reused, So the Import Request Names the Republished File.
    let request_id = format!("{request_id}/{}", metadata.artifact_id);
    let published = artifact.stored.request.as_ref().and_then(|request| request.file.as_ref()).and_then(|file| file.metadata.as_ref());
    let input = published.and_then(|file| file.scope.as_deref()).is_some_and(|scope| scope.starts_with("root/"));
    let file = FileMetadata {
        id: format!("imported/{request_id}"),
        scope: if input { None } else { Some(crate::host::content::artifact_scope(scope)?.to_string()) },
        media_type: published.map(|file| file.media_type.clone()).or(metadata.content_type.clone()).unwrap_or_default(),
        // Storage Refuses the File Unless Its Bytes Match the Archive's Manifest.
        expected_length: Some(artifact.length),
        expected_sha256: Some(artifact.sha256.clone()),
    };
    let publish = async {
        let mut production = Production::create(context, "Import Execution", &request_id, file).await?;
        let copied = imported.copy_artifact(&artifact, &mut production).map(|_| ()).map_err(Error::from);
        production.finish(copied).await
    };
    let reference = if input {
        crate::host::files::default::retain(context, &artifact.sha256, artifact.length, publish).await?
    } else {
        publish.await?
    };
    crate::host::content::restore_artifact(context, artifact.stored, reference, &request_id).await
}

/* === Tests === */

crate::native::unary!(ExecutionsImportRequest, ExecutionsImportResponse, context, "dokime.host.v1", "Executions", "Import");
