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
use std::time::Duration;

// Third Party Imports
use harmos_operations::storage::watch_file_production_response::Event;
use harmos_operations::storage::{GetFileProduction, GetFileProductionRequest, WatchFileProduction, WatchFileProductionRequest};
use harmos_protocol::model::{FileMetadata, FileReference, Upload, UploadState};
use harmos_runtime::Identifier;
use harmos_runtime::operations::{StreamSettings, native_stream};
use harmos_runtime::storage::{FilePhase, StoragePolicy};
use prost::Message;
use sha2::{Digest, Sha256};
use tokio::time::Instant;
use uuid::Uuid;

// Local Imports
use crate::host::Context;
use crate::host::content::{artifact_identifier, artifact_scope, commit, owner, record, record_key};
use crate::host::files::{self, transfer, uploads};
use crate::{Error, Result};
use dokime_protocol::host::content::ArtifactsCreateRequest;
use dokime_protocol::host::files::{
    UploadsAppendRequest, UploadsCreateRequest, UploadsDeleteRequest, UploadsPublishRequest, UploadsResumeRequest,
};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState, CaptureGap, CaptureGapReason};
use dokime_storage::{Evidence, ExecutionState, StoredArtifact};

/* === Constants === */

// What Harmos 0.1.34 Says When It Refuses a Writer for Good; It Reports These as Invalid Input Without a Distinct Kind.
const LOST_WRITER: [&str; 3] = ["expired or fenced", "session unavailable or expired", "production is abandoned"];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Execution Artifact That Only Ever Grows Until It Closes; Readers See It at Once With Its Live Size.
pub struct GrowingArtifact {
    context: Context,
    request: ArtifactsCreateRequest,
    artifact: ArtifactMetadata,
    upload: Upload,
    /// Prefix of This Upload's Request Identities; Each Upload of a Continued Artifact Has Its Own.
    writes: String,
    chunk_bytes: usize,
    digest: Sha256,
    length: u64,
    /// When Storage Last Saw Its Writer; It Abandons an Upload Idle for Its File Session Timeout.
    renewed: Instant,
    renewals: u64,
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
                request_id: format!("{}/append/{}", self.writes, self.length),
            };
            let response = uploads::append::handle(&self.context, request).await?;
            self.upload = response.upload.ok_or_else(|| Error::Precondition("Append Artifact: Return Its Live Upload".into()))?;
            self.digest.update(data);
            self.length += data.len() as u64;
            self.renewed = Instant::now();
            self.context.artifacts.grown(&self.artifact.artifact_id, Some(self.length));
        }
        Ok(())
    }
    /// Renews the Upload's Writer When It Has Been Idle Long Enough That Storage Could Abandon It Before the Next Call.
    ///
    /// A quiet source can leave an artifact without appends for longer than the file session timeout; without renewal
    /// storage abandons the upload and the artifact can no longer close.
    pub async fn keep_alive(&mut self) -> Result<()> {
        if self.renewed.elapsed() < renewal_interval() {
            return Ok(());
        }
        self.renewals += 1;
        let request = UploadsResumeRequest {
            upload: Some(self.upload.clone()),
            request_id: format!("{}/renew/{}", self.writes, self.renewals),
        };
        let response = uploads::resume::handle(&self.context, request).await?;
        self.upload = response.upload.ok_or_else(|| Error::Precondition("Renew Artifact: Return Its Live Upload".into()))?;
        self.renewed = Instant::now();
        Ok(())
    }
    /// Publishes Every Appended Byte and Adds the Final Complete Record.
    /// Renews a Writer Left Quiet First, So a Close Queued Behind Others Still Finds Its Session.
    pub async fn close(mut self) -> Result<ArtifactMetadata> {
        self.keep_alive().await?;
        let request = UploadsPublishRequest {
            upload: Some(self.upload),
            length: self.length,
            sha256: self.digest.finalize().to_vec(),
            request_id: format!("{}/publish", self.writes),
        };
        let file = uploads::publish::handle(&self.context, request).await?;
        let file = file.upload.ok_or_else(|| Error::Precondition("Close Artifact: Return Its Published File".into()))?;
        complete(&self.context, self.request, self.artifact, file, &format!("{}/close", self.writes)).await
    }
}

/* === Public Functions === */

/// Starts an Unpublished Upload and Adds Its Growing Record, Visible at Once With Its Current Size.
pub async fn open_artifact(context: &Context, scope: ArtifactScope, filename: &str, content_type: &str) -> Result<GrowingArtifact> {
    let request_id = format!("growing/{}", Uuid::now_v7());
    open(context, scope, filename, content_type, request_id.clone(), request_id).await
}

/// Opens the Execution's One Growing Artifact Named `filename`, So Later Bytes of a Source Never Split Across Artifacts.
///
/// A recorded artifact continues: its bytes so far are copied into a new upload before its record moves there, so readers
/// always see every byte, then its previous file is released. One whose writer storage gave up on closes with its durable
/// bytes first.
pub async fn continue_artifact(context: &Context, scope: ArtifactScope, filename: &str, content_type: &str) -> Result<GrowingArtifact> {
    let mut request = ArtifactsCreateRequest {
        file: None,
        scope: Some(scope.clone()),
        filename: filename.into(),
        content_type: content_type.into(),
        request_id: format!("continued/{filename}"),
        metadata: None,
    };
    let owner = owner(context, &mut request)?;
    let identifier = artifact_identifier(&owner, &request.request_id);
    let writes = format!("{}/{}", request.request_id, Uuid::now_v7());
    let mut recorded = match super::artifact(context, &identifier).await {
        Ok(recorded) => recorded,
        Err(Error::NotFound(_)) => return open(context, scope, filename, content_type, request.request_id, writes).await,
        Err(error) => return Err(error),
    };
    if recorded.upload.is_some() {
        abandoned(context, recorded).await?;
        recorded = super::artifact(context, &identifier).await?;
    }
    let (Some(mut request), Some(artifact)) = (recorded.request, recorded.artifact) else {
        return Err(Error::Precondition("Continue Artifact: Restore Its Complete Record".into()));
    };
    let previous = request.file.take().ok_or_else(|| Error::Precondition("Continue Artifact: Restore Its Published File".into()))?;
    let (upload, chunk_bytes) = start(context, &owner, content_type, &writes).await?;
    let mut continued = GrowingArtifact {
        context: context.clone(),
        request,
        artifact: ArtifactMetadata {
            upload_id: upload.id.clone(),
            sha256: String::new(),
            state: ArtifactState::Growing as i32,
            ..artifact
        },
        upload,
        writes,
        chunk_bytes,
        digest: Sha256::new(),
        length: 0,
        renewed: Instant::now(),
        renewals: 0,
    };
    let copied = async {
        let mut reader = transfer::NativeReader::new(context, previous.clone(), None)?;
        while let Some(data) = reader.next_chunk().await? {
            continued.append(&data).await?;
        }
        // The Previous File Is Released Only Once Every Copied Byte Is Durable, So a Lost Writer Never Loses Them.
        let durable = durable(context, &continued.upload, continued.length, |_| {});
        crate::host::complete("Continue Artifact", context.settings.watch_timeout, durable).await?;
        continued.artifact.size_bytes = continued.length;
        let stored = StoredArtifact {
            request: Some(continued.request.clone()),
            artifact: Some(continued.artifact.clone()),
            upload: Some(continued.upload.clone()),
        };
        let _guard = context.administration.lock().await;
        crate::host::evidence::require_open(context, None, scope.execution_id.as_deref(), "Continue Artifact").await?;
        let key = record_key(&continued.artifact.artifact_id, 1);
        record(context, &key, owner, &stored, &format!("{}/record", continued.writes)).await
    }
    .await;
    // Bytes Not Yet Recorded Leave the Previous File in Place; Once Recorded, the Previous File Is Released. A Failed Record
    // May Still Have Landed, So the Upload Goes Only When the Record Does Not Name It.
    let released = match copied {
        Ok(_) => previous,
        Err(error) if super::names(context, &identifier, &continued.upload.id).await => return Err(error),
        Err(error) => {
            let request = UploadsDeleteRequest {
                upload: Some(continued.upload),
                request_id: format!("{}/discard", continued.writes),
            };
            if let Err(cleanup) = uploads::delete::handle(context, request).await {
                tracing::warn!(artifact = %identifier, error = %cleanup, "Continue Artifact: Remove Its Unrecorded Upload");
            }
            return Err(error);
        }
    };
    if let Err(error) = files::delete::release(context, released, &format!("{}/release", continued.writes)).await {
        tracing::warn!(artifact = %identifier, %error, "Continue Artifact: Release Its Previous File");
    }
    Ok(continued)
}

/// Closes Every Growing Artifact an Ending Execution Left Open With Its Durable Bytes, So Sealing Never Waits on One.
pub async fn settle(context: &Context, execution: &str) -> Result<()> {
    let cycle = context.host.store().metadata(execution)?.execution.cycle;
    // Each Artifact Closes Independently, So Many Left Open Never Queue Behind One Another.
    let mut closing = tokio::task::JoinSet::new();
    for stored in super::scoped_records(context, Some(&cycle), Some(execution)).await? {
        let Some(artifact) = stored.artifact.clone().filter(|_| stored.upload.is_some()) else { continue };
        let context = context.clone();
        closing.spawn(async move { (artifact, abandoned(&context, stored).await) });
    }
    while let Some(joined) = closing.join_next().await {
        let (artifact, error) = match joined {
            Ok((_, Ok(_))) => continue,
            Ok((artifact, Err(error))) => (Some(artifact), error.to_string()),
            Err(error) => (None, error.to_string()),
        };
        tracing::warn!(%execution, %error, "Close Growing Artifact");
        let Some(artifact) = artifact else { continue };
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
        if let Err(error) = context.host.store().append(execution, evidence).await {
            tracing::warn!(%execution, %error, "Record Unclosed Growing Artifact");
        }
    }
    Ok(())
}

/// Closes Every Growing Artifact a Previous Host Run Left Open and Records the Interruption in Its Open Execution.
pub async fn recover(context: &Context) -> Result<()> {
    let records = super::scoped_records(context, None, None).await?;
    for stored in records.into_iter().filter(|stored| stored.upload.is_some()) {
        let execution = owner_execution(&stored);
        if let Err(error) = interrupted(context, stored).await {
            tracing::warn!(?execution, %error, "Close Interrupted Growing Artifact");
        }
    }
    Ok(())
}

/// Each Growing Artifact in `artifacts` Takes Its Live Size: One This Host Writes From Memory, Any Other Read From Its Upload
/// Now; One That Closed Since Takes Its Final Record.
pub(crate) async fn overlay(context: &Context, artifacts: &mut [ArtifactMetadata]) -> Result<()> {
    for artifact in artifacts.iter_mut().filter(|artifact| growing_state(artifact)) {
        if let Some(length) = context.artifacts.size(&artifact.artifact_id) {
            artifact.size_bytes = length;
            continue;
        }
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
    // Storage Reports No Durable Bytes for an Abandoned Production, Yet Serves Every Byte It Retained.
    let durable = if progress.phase == FilePhase::Abandoned { progress.length } else { response.durable_length };
    Ok(transfer::progress(file, progress, response.writer_generation, response.accepted_length, durable))
}

/// Whether Storage Refused an Artifact's Writer for Good Because It Expired, Was Fenced or Its Production Was Abandoned.
///
/// Harmos reports these as invalid input or a conflict with no distinct storage kind, so only the native failure's message
/// names them.
pub fn writer_lost(error: &Error) -> bool {
    matches!(error, Error::Native { .. }) && LOST_WRITER.iter().any(|reason| error.to_string().contains(reason))
}

/// How Often an Idle Growing Artifact Renews Its Writer: a Third of the File Session Timeout the Host Composes Storage With.
pub fn renewal_interval() -> Duration {
    StoragePolicy::default().file_session_timeout / 3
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
    gap(context, &execution, &closed.filename, closed.size_bytes).await?;
    Ok(())
}

fn owner_execution(stored: &StoredArtifact) -> Option<String> {
    stored.request.as_ref().and_then(|request| request.scope.as_ref()).and_then(|scope| scope.execution_id.clone())
}

fn growing_state(artifact: &ArtifactMetadata) -> bool {
    artifact.state == ArtifactState::Growing as i32
}

// Starts an Upload and Adds the Growing Record Naming It.
async fn open(
    context: &Context, scope: ArtifactScope, filename: &str, content_type: &str, request_id: String, writes: String,
) -> Result<GrowingArtifact> {
    let execution = scope.execution_id.clone().ok_or_else(|| Error::Invalid("Open Artifact: Select Its Execution".into()))?;
    let mut request = ArtifactsCreateRequest {
        file: None,
        scope: Some(scope),
        filename: filename.into(),
        content_type: content_type.into(),
        request_id,
        metadata: None,
    };
    let owner = owner(context, &mut request)?;
    let _guard = context.administration.lock().await;
    crate::host::evidence::require_open(context, None, Some(&execution), "Open Artifact").await?;
    let (upload, chunk_bytes) = start(context, &owner, content_type, &writes).await?;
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
    commit(context, &key, owner, None, None, &stored, &format!("{writes}/record")).await?;
    context.artifacts.grown(&artifact.artifact_id, Some(0));
    Ok(GrowingArtifact {
        context: context.clone(),
        request,
        artifact,
        upload,
        writes,
        chunk_bytes,
        digest: Sha256::new(),
        length: 0,
        renewed: Instant::now(),
        renewals: 0,
    })
}

// Starts an Unpublished Upload in the Owner's Scope, Returning It and Its Chunk Size.
async fn start(context: &Context, owner: &Identifier, content_type: &str, writes: &str) -> Result<(Upload, usize)> {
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
            request_id: format!("{writes}/create"),
        },
    )
    .await?;
    let upload = created.upload.ok_or_else(|| Error::Precondition("Open Artifact: Return Its Live Upload".into()))?;
    Ok((upload, usize::try_from(created.chunk_bytes).unwrap_or(usize::MAX).max(1)))
}

// Records the Complete Version That Supersedes the Growing One.
async fn complete(
    context: &Context, request: ArtifactsCreateRequest, artifact: ArtifactMetadata, file: FileReference, record_id: &str,
) -> Result<ArtifactMetadata> {
    let scope = request.scope.as_ref().ok_or_else(|| Error::Precondition("Close Artifact: Restore Its Scope".into()))?;
    let owner = artifact_scope(scope)?;
    let artifact = ArtifactMetadata {
        size_bytes: file.length,
        sha256: crate::host::views::hex(&file.sha256),
        state: ArtifactState::Complete as i32,
        ..artifact
    };
    let stored = StoredArtifact {
        request: Some(ArtifactsCreateRequest { file: Some(file), ..request }),
        artifact: Some(artifact.clone()),
        upload: None,
    };
    {
        let _guard = context.administration.lock().await;
        record(context, &record_key(&artifact.artifact_id, 1), owner, &stored, record_id).await?;
    }
    context.artifacts.grown(&artifact.artifact_id, None);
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
        // Storage Gave Up on the Writer; the Artifact Still Closes, So It Never Blocks Export.
        Ok(current) if current.state == UploadState::Abandoned as i32 => salvage(context, &request, &artifact, &attempt, &current).await?,
        // Publication Finished but Its Final Record Was Lost.
        lookup => {
            let scope = artifact_scope(request.scope.as_ref().unwrap_or(&ArtifactScope::default()))?;
            let item =
                harmos_runtime::Identifier::new(upload.id.clone()).map_err(|source| Error::Invalid(format!("Close Artifact: {source}")))?;
            match crate::host::evidence::archive::published(context, scope, Some(item), None).await?.pop() {
                Some(file) => file,
                // Without a Publication, a Failed Lookup (Usually a Deadline) Is Why the Artifact Stays Open.
                None => return Err(lookup.err().unwrap_or_else(|| Error::NotFound("Close Artifact: Restore Its Published File".into()))),
            }
        }
    };
    complete(context, request, artifact, file, &format!("{attempt}/close")).await
}

// Hashes the First `length` Durable Bytes of a Live Upload.
async fn durable_digest(context: &Context, upload: &Upload, length: u64) -> Result<Vec<u8>> {
    let mut digest = Sha256::new();
    durable(context, upload, length, |data| digest.update(data)).await?;
    Ok(digest.finalize().to_vec())
}

// Publishes What an Abandoned Upload Still Serves as a New File, Usually Nothing; a Gap Marks Where Its Bytes Stop.
async fn salvage(
    context: &Context, request: &ArtifactsCreateRequest, artifact: &ArtifactMetadata, attempt: &str, abandoned: &Upload,
) -> Result<FileReference> {
    let mut bytes = Vec::new();
    let read = durable(context, abandoned, abandoned.durable_length, |data| bytes.extend_from_slice(data));
    if let Err(error) = crate::host::complete("Close Artifact", context.settings.read_timeout, read).await {
        tracing::warn!(artifact = %artifact.artifact_id, %error, "Close Abandoned Artifact: Its Bytes Are Unreadable, So It Closes Empty");
        bytes.clear();
    }
    let scope = artifact_scope(request.scope.as_ref().unwrap_or(&ArtifactScope::default()))?;
    let created = uploads::create::derived(
        context,
        UploadsCreateRequest {
            metadata: Some(FileMetadata {
                id: String::new(),
                scope: Some(scope.to_string()),
                media_type: request.content_type.clone(),
                expected_length: None,
                expected_sha256: None,
            }),
            request_id: format!("{attempt}/salvage"),
        },
    )
    .await?;
    let mut upload = created.upload.ok_or_else(|| Error::Precondition("Close Artifact: Return Its Salvage Upload".into()))?;
    let chunk = usize::try_from(created.chunk_bytes).unwrap_or(usize::MAX).max(1);
    let mut offset = 0;
    for data in bytes.chunks(chunk) {
        let request = UploadsAppendRequest {
            upload: Some(upload),
            offset,
            data: data.to_vec(),
            request_id: format!("{attempt}/salvage/{offset}"),
        };
        upload = uploads::append::handle(context, request)
            .await?
            .upload
            .ok_or_else(|| Error::Precondition("Close Artifact: Return Its Salvage Upload".into()))?;
        offset += data.len() as u64;
    }
    let published = UploadsPublishRequest {
        upload: Some(upload),
        length: offset,
        sha256: Sha256::digest(&bytes).to_vec(),
        request_id: format!("{attempt}/salvage/publish"),
    };
    let file = uploads::publish::handle(context, published)
        .await?
        .upload
        .ok_or_else(|| Error::Precondition("Close Artifact: Return Its Published File".into()))?;
    if let Some(execution) = request.scope.as_ref().and_then(|scope| scope.execution_id.as_deref())
        && context.host.store().metadata(execution)?.state == ExecutionState::Open
    {
        gap(context, execution, &artifact.filename, offset).await?;
    }
    Ok(file)
}

// Records Where an Artifact's Captured Bytes Stop.
async fn gap(context: &Context, execution: &str, path: &str, offset: u64) -> Result<()> {
    let gap = CaptureGap {
        path: path.into(),
        offset,
        reason: CaptureGapReason::Interrupted as i32,
    };
    let now = context.host.now_ns();
    context
        .host
        .store()
        .append(
            execution,
            Evidence {
                kind: "capture:gap".into(),
                payload: gap.encode_to_vec(),
                source_ns: now,
                receipt_ns: now,
                ..Default::default()
            },
        )
        .await?;
    Ok(())
}

// Feeds the First `length` Durable Bytes of an Upload to `sink`.
async fn durable(context: &Context, upload: &Upload, length: u64, mut sink: impl FnMut(&[u8])) -> Result<()> {
    if length == 0 {
        return Ok(());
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
                sink(&batch.bytes[..taken]);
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
    Ok(())
}

/* === Tests === */
