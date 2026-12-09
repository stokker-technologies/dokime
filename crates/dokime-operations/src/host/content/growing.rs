/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Growing Artifacts

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;

// Third Party Imports
use harmos_operations::storage::watch_file_production_response::Event;
use harmos_operations::storage::{GetFileProduction, GetFileProductionRequest, WatchFileProduction, WatchFileProductionRequest};
use harmos_protocol::model::{FileMetadata, FileReference, Upload, UploadState};
use harmos_runtime::operations::{StreamSettings, native_stream};
use harmos_runtime::storage::FilePhase;
use prost::Message;
use sha2::{Digest, Sha256};
use uuid::Uuid;

// Local Imports
use crate::host::Context;
use crate::host::content::{artifact_identifier, artifact_records, artifact_scope, commit, owner, record_key};
use crate::host::files::{transfer, uploads};
use crate::{Error, Result};
use dokime_protocol::host::content::ArtifactsCreateRequest;
use dokime_protocol::host::files::{UploadsAppendRequest, UploadsCreateRequest, UploadsPublishRequest, UploadsResumeRequest};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState, CaptureGap, CaptureGapReason};
use dokime_storage::{Evidence, ExecutionState, StoredArtifact};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Execution Artifact That Only Ever Grows Until It Closes; Readers See It at Once With Its Live Size.
pub struct GrowingArtifact {
    context: Context,
    request: ArtifactsCreateRequest,
    artifact: ArtifactMetadata,
    upload: Upload,
    chunk_bytes: usize,
    digest: Sha256,
    length: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl GrowingArtifact {
    /// The Growing Record Readers See Until It Closes.
    pub fn metadata(&self) -> &ArtifactMetadata {
        &self.artifact
    }
    /// Extends the Artifact by `bytes`; Readers Following Its Upload See the New Size, and No Runtime Change Is Raised.
    pub async fn append(&mut self, bytes: &[u8]) -> Result<()> {
        for data in bytes.chunks(self.chunk_bytes) {
            let request = UploadsAppendRequest {
                upload: Some(self.upload.clone()),
                offset: self.length,
                data: data.to_vec(),
                request_id: format!("{}/append/{}", self.request.request_id, self.length),
            };
            let response = uploads::append::handle(&self.context, request).await?;
            self.upload = response.upload.ok_or_else(|| Error::Precondition("Append Artifact: Return Its Live Upload".into()))?;
            self.digest.update(data);
            self.length += data.len() as u64;
        }
        Ok(())
    }
    /// Publishes Every Appended Byte and Adds the Final Complete Record.
    pub async fn close(self) -> Result<ArtifactMetadata> {
        let request = UploadsPublishRequest {
            upload: Some(self.upload),
            length: self.length,
            sha256: self.digest.finalize().to_vec(),
            request_id: format!("{}/publish", self.request.request_id),
        };
        let file = uploads::publish::handle(&self.context, request).await?;
        let file = file.upload.ok_or_else(|| Error::Precondition("Close Artifact: Return Its Published File".into()))?;
        complete(&self.context, self.request, self.artifact, file).await
    }
}

/* === Public Functions === */

/// Starts an Unpublished Upload and Adds Its Growing Record, Visible at Once With Its Current Size.
pub async fn open_artifact(context: &Context, scope: ArtifactScope, filename: &str, content_type: &str) -> Result<GrowingArtifact> {
    let execution = scope.execution_id.clone().ok_or_else(|| Error::Invalid("Open Artifact: Select Its Execution".into()))?;
    let mut request = ArtifactsCreateRequest {
        file: None,
        scope: Some(scope),
        filename: filename.into(),
        content_type: content_type.into(),
        request_id: format!("growing/{}", Uuid::now_v7()),
        metadata: None,
    };
    let owner = owner(context, &mut request)?;
    let _guard = context.administration.lock().await;
    crate::host::evidence::require_open(context, None, Some(&execution), "Open Artifact")?;
    let created = uploads::create::derived(
        context,
        UploadsCreateRequest {
            metadata: Some(FileMetadata {
                id: String::new(),
                scope: Some(owner.to_string()),
                media_type: content_type.into(),
                expected_length: None,
                expected_sha256: None,
            }),
            request_id: format!("{}/create", request.request_id),
        },
    )
    .await?;
    let upload = created.upload.ok_or_else(|| Error::Precondition("Open Artifact: Return Its Live Upload".into()))?;
    let artifact = ArtifactMetadata {
        artifact_id: artifact_identifier(&owner, &request.request_id),
        upload_id: upload.id.clone(),
        scope: request.scope.clone(),
        filename: request.filename.clone(),
        content_type: Some(request.content_type.clone()),
        size_bytes: 0,
        sha256: String::new(),
        state: ArtifactState::Growing as i32,
        created_at: Some(crate::host::projection::timestamp(context.host.now_ns())),
    };
    let stored = StoredArtifact {
        request: Some(request.clone()),
        artifact: Some(artifact.clone()),
        upload: Some(upload.clone()),
    };
    let key = record_key(&artifact.artifact_id, 0);
    commit(context, &key, owner, None, &stored, &format!("{}/record", request.request_id)).await?;
    Ok(GrowingArtifact {
        context: context.clone(),
        request,
        artifact,
        upload,
        chunk_bytes: usize::try_from(created.chunk_bytes).unwrap_or(usize::MAX).max(1),
        digest: Sha256::new(),
        length: 0,
    })
}

/// Closes Every Growing Artifact an Ending Execution Left Open With Its Durable Bytes, So Sealing Never Waits on One.
pub async fn settle(context: &Context, execution: &str) -> Result<()> {
    let cycle = context.host.store().metadata(execution)?.execution.cycle;
    for stored in super::scoped_records(context, &cycle, Some(execution)).await? {
        let Some(artifact) = stored.artifact.clone().filter(|_| stored.upload.is_some()) else { continue };
        if let Err(error) = abandoned(context, stored).await {
            tracing::warn!(%execution, %error, "Close Growing Artifact");
            // The Execution's Evidence Records That This Artifact's Bytes Are Missing.
            let gap = CaptureGap {
                path: artifact.filename,
                offset: artifact.size_bytes,
                reason: CaptureGapReason::Interrupted as i32,
            };
            let now = context.host.now_ns();
            let evidence = Evidence {
                kind: "capture:gap".into(),
                payload: gap.encode_to_vec(),
                source_ns: now,
                receipt_ns: now,
                ..Default::default()
            };
            if let Err(error) = context.host.store().append(execution, evidence) {
                tracing::warn!(%execution, %error, "Record Unclosed Growing Artifact");
            }
        }
    }
    Ok(())
}

/// Indexes Artifacts Saved Before Scope Markers, Then Closes Every Growing Artifact a Previous Host Run Left Open and Records the Interruption in Its Open Execution.
pub async fn recover(context: &Context) -> Result<()> {
    let records = artifact_records(context).await?;
    super::index_scopes(context, &records).await?;
    for stored in records.into_iter().filter(|stored| stored.upload.is_some()) {
        let execution = owner_execution(&stored);
        if let Err(error) = interrupted(context, stored).await {
            tracing::warn!(?execution, %error, "Close Interrupted Growing Artifact");
        }
    }
    Ok(())
}

/// Each Growing Artifact in `artifacts` Takes Its Live Size, Read From Its Upload Now; One That Closed Since Takes Its Final Record.
pub(crate) async fn overlay(context: &Context, artifacts: &mut [ArtifactMetadata]) -> Result<()> {
    for artifact in artifacts.iter_mut().filter(|artifact| growing_state(artifact)) {
        let stored = super::artifact(context, &artifact.artifact_id).await?;
        match (&stored.upload, stored.artifact) {
            // An Upload Storage No Longer Tracks Keeps Its Recorded Size Until Its Final Record Lands.
            (Some(upload), _) => {
                if let Ok(upload) = live(context, upload).await {
                    artifact.size_bytes = upload.accepted_length;
                }
            }
            (None, Some(closed)) => *artifact = closed,
            (None, None) => {}
        }
    }
    Ok(())
}

/// The Upload's Current Writer, Lengths and Phase.
pub(crate) async fn live(context: &Context, upload: &Upload) -> Result<Upload> {
    let file = transfer::staged(upload)?;
    let response = context.storage::<GetFileProduction>(GetFileProductionRequest { file: Some(file.clone()), at: None }).await?;
    let progress = response.production.ok_or_else(|| Error::NotFound("Read Growing Artifact: Restore Its Live Upload".into()))?;
    Ok(transfer::progress(file, progress, response.writer_generation, response.accepted_length, response.durable_length))
}

/* === Private Functions === */

async fn interrupted(context: &Context, stored: StoredArtifact) -> Result<()> {
    let execution = owner_execution(&stored);
    let closed = abandoned(context, stored).await?;
    let Some(execution) = execution else { return Ok(()) };
    let store = context.host.store();
    if store.metadata(&execution)?.state != ExecutionState::Open {
        return Ok(());
    }
    let gap = CaptureGap {
        path: closed.filename,
        offset: closed.size_bytes,
        reason: CaptureGapReason::Interrupted as i32,
    };
    let now = context.host.now_ns();
    store.append(
        &execution,
        Evidence {
            kind: "capture:gap".into(),
            payload: gap.encode_to_vec(),
            source_ns: now,
            receipt_ns: now,
            ..Default::default()
        },
    )?;
    Ok(())
}

fn owner_execution(stored: &StoredArtifact) -> Option<String> {
    stored.request.as_ref().and_then(|request| request.scope.as_ref()).and_then(|scope| scope.execution_id.clone())
}

fn growing_state(artifact: &ArtifactMetadata) -> bool {
    artifact.state == ArtifactState::Growing as i32
}

// Adds the Complete Record That Supersedes the Growing One.
async fn complete(
    context: &Context, request: ArtifactsCreateRequest, artifact: ArtifactMetadata, file: FileReference,
) -> Result<ArtifactMetadata> {
    let scope = request.scope.as_ref().ok_or_else(|| Error::Precondition("Close Artifact: Restore Its Scope".into()))?;
    let owner = artifact_scope(scope)?;
    let artifact = ArtifactMetadata {
        size_bytes: file.length,
        sha256: crate::host::views::hex(&file.sha256),
        state: ArtifactState::Complete as i32,
        ..artifact
    };
    let record = format!("{}/close", request.request_id);
    let stored = StoredArtifact {
        request: Some(ArtifactsCreateRequest { file: Some(file), ..request }),
        artifact: Some(artifact.clone()),
        upload: None,
    };
    {
        let _guard = context.administration.lock().await;
        commit(context, &record_key(&artifact.artifact_id, 1), owner, None, &stored, &record).await?;
    }
    Ok(artifact)
}

// Fences the Writer an Abandoned Artifact Left, Then Publishes Exactly the Bytes It Holds; a Publication Whose Record Was Lost Is Found Again.
async fn abandoned(context: &Context, stored: StoredArtifact) -> Result<ArtifactMetadata> {
    let (Some(request), Some(artifact), Some(upload)) = (stored.request, stored.artifact, stored.upload) else {
        return Err(Error::Precondition("Close Artifact: Restore Its Growing Record".into()));
    };
    // Each Attempt Claims Its Own Writer, So a Retried Recovery Never Replays a Fenced One.
    let attempt = format!("{}/settle/{}", request.request_id, Uuid::now_v7());
    let file = match live(context, &upload).await {
        Ok(current) if current.state == UploadState::Producing as i32 => {
            let resumed = uploads::resume::handle(
                context,
                UploadsResumeRequest {
                    upload: Some(current),
                    request_id: format!("{attempt}/resume"),
                },
            )
            .await?
            .upload
            .ok_or_else(|| Error::Precondition("Close Artifact: Claim Its Abandoned Writer".into()))?;
            let length = resumed.accepted_length;
            let sha256 =
                crate::host::complete("Close Artifact", context.settings.watch_timeout, durable_digest(context, &resumed, length)).await?;
            let published = UploadsPublishRequest {
                upload: Some(resumed),
                length,
                sha256,
                request_id: format!("{attempt}/publish"),
            };
            uploads::publish::handle(context, published)
                .await?
                .upload
                .ok_or_else(|| Error::Precondition("Close Artifact: Return Its Published File".into()))?
        }
        Ok(current) if current.state == UploadState::Abandoned as i32 => {
            return Err(Error::Precondition("Close Artifact: Its Upload Was Abandoned; Restore Its Bytes".into()));
        }
        // Publication Finished but Its Final Record Was Lost.
        _ => {
            let scope = artifact_scope(request.scope.as_ref().unwrap_or(&ArtifactScope::default()))?;
            let item =
                harmos_runtime::Identifier::new(upload.id.clone()).map_err(|source| Error::Invalid(format!("Close Artifact: {source}")))?;
            crate::host::evidence::archive::published(context, scope, Some(item), None)
                .await?
                .pop()
                .ok_or_else(|| Error::NotFound("Close Artifact: Restore Its Published File".into()))?
        }
    };
    complete(context, request, artifact, file).await
}

// Hashes the First `length` Durable Bytes of a Live Upload.
async fn durable_digest(context: &Context, upload: &Upload, length: u64) -> Result<Vec<u8>> {
    let mut digest = Sha256::new();
    if length == 0 {
        return Ok(digest.finalize().to_vec());
    }
    let limits = StreamSettings {
        items: NonZeroUsize::new(context.settings.stream_buffer).unwrap(),
        bytes: NonZeroUsize::new(context.settings.message_bytes).unwrap(),
    };
    let (send, receive) = native_stream(limits).map_err(|cause| Error::Unavailable(format!("Close Artifact: {cause}")))?;
    let request = WatchFileProductionRequest {
        file: Some(transfer::staged(upload)?),
        offset: 0,
    };
    let invocation = context
        .operations
        .submit_native::<WatchFileProduction>(request, send)
        .map_err(|cause| Error::Unavailable(format!("Close Artifact: {cause}")))?;
    let mut offset = 0;
    while offset < length {
        let Some(value) = receive.recv().await else { break };
        match &value.event {
            Some(Event::Data(batch)) if batch.offset == offset => {
                let taken = (length - offset).min(batch.bytes.len() as u64) as usize;
                digest.update(&batch.bytes[..taken]);
                offset += taken as u64;
            }
            Some(Event::Progress(progress)) if progress.phase != FilePhase::Producing => break,
            _ => {}
        }
    }
    invocation.request_cancel();
    let _ = invocation.await;
    if offset != length {
        return Err(Error::Precondition("Close Artifact: Read Every Durable Byte Before Publishing".into()));
    }
    Ok(digest.finalize().to_vec())
}

/* === Tests === */
