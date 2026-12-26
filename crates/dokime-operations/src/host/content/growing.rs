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
use harmos_protocol::model::{FileReference, Upload, UploadState};
use harmos_runtime::Identifier;
use harmos_runtime::operations::{StreamSettings, native_stream};
use harmos_runtime::storage::{self, FilePhase, StorageFile};
use prost::Message;
use tokio::time::{self, Instant};
use uuid::Uuid;

// Local Imports
use crate::host::Context;
use crate::host::content::{artifact_identifier, artifact_scope, commit, owner, record, record_key};
use crate::host::files::{self, transfer};
use crate::{Error, Result};
use dokime_protocol::host::content::ArtifactsCreateRequest;
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState, CaptureGap, CaptureGapReason};
use dokime_storage::{Evidence, ExecutionState, StoredArtifact};

/* === Constants === */

/// Pause Before Looking Again at an Upload Whose Writer Could Not Be Claimed.
const CLAIM_RETRY: Duration = Duration::from_millis(10);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One Execution Artifact That Only Ever Grows Until It Closes; Readers See It at Once With Its Live Size.
///
/// It writes through a native storage producer, which holds its writer for as long as it lives however quiet its
/// source is; dropping it leaves the production to storage's resume timeout, after which settling closes it.
pub struct GrowingArtifact {
    context: Context,
    request: ArtifactsCreateRequest,
    artifact: ArtifactMetadata,
    upload: Upload,
    file: StorageFile,
    /// Prefix of This Upload's Request Identities; Each Upload of a Continued Artifact Has Its Own.
    writes: String,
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
        if bytes.is_empty() {
            return Ok(());
        }
        self.file.write_all(bytes.to_vec()).await.map_err(native_error)?;
        self.length += bytes.len() as u64;
        self.context.artifacts.grown(&self.artifact.artifact_id, Some(self.length));
        Ok(())
    }
    /// Publishes Every Appended Byte and Adds the Final Complete Record.
    pub async fn close(mut self) -> Result<ArtifactMetadata> {
        let file = self.file.finish().await.map_err(native_error)?;
        complete(&self.context, self.request, self.artifact, file.into(), &format!("{}/close", self.writes)).await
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
        ..Default::default()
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
    let (upload, file) = produce(context, &owner, content_type).await?;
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
        file,
        writes,
        length: 0,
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
        let _guard = context.administration.lock().await;
        // It May Have Been Moved While Its Bytes Were Copied.
        if let Some(current) = super::artifact(context, &identifier).await?.artifact {
            continued.artifact.filename = current.filename;
        }
        let stored = StoredArtifact {
            request: Some(continued.request.clone()),
            artifact: Some(continued.artifact.clone()),
            upload: Some(continued.upload.clone()),
        };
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
            if let Err(cleanup) = continued.file.abort().await {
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
        ..Default::default()
    };
    let owner = owner(context, &mut request)?;
    let _guard = context.administration.lock().await;
    crate::host::evidence::require_open(context, None, Some(&execution), "Open Artifact").await?;
    let (upload, file) = produce(context, &owner, content_type).await?;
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
        ..Default::default()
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
        file,
        writes,
        length: 0,
    })
}

// Starts a Native Production in the Owner's Scope, Returning Its Upload as Readers Find It and Its Writer.
async fn produce(context: &Context, owner: &Identifier, content_type: &str) -> Result<(Upload, StorageFile)> {
    let id = Identifier::new(format!("growing-{}", Uuid::now_v7())).map_err(|source| Error::Invalid(format!("Open Artifact: {source}")))?;
    let metadata = storage::FileMetadata {
        id,
        scope: Some(owner.clone()),
        media_type: content_type.into(),
        expected_length: None,
        expected_sha256: None,
    };
    let store = context.host.store();
    let file = store.storage()?.produce_file(metadata).await.map_err(native_error)?;
    let session = file.session().ok_or_else(|| Error::Precondition("Open Artifact: Return Its Live Upload".into()))?;
    let upload = Upload {
        id: session.id.to_string(),
        history: Some(session.history.clone().into()),
        writer_generation: session.generation,
        accepted_length: 0,
        durable_length: 0,
        state: UploadState::Producing as i32,
    };
    Ok((upload, file))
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
    let started = Instant::now();
    let file = loop {
        break match live(context, &upload).await {
            Ok(current) if current.state == UploadState::Producing as i32 => {
                // Claiming the Writer Fences Any Other, Then Every Byte Storage Accepted Is Published.
                let mut file = match context.host.store().storage()?.resume_file(&transfer::session(Some(current))?).await {
                    Ok(file) => file,
                    // Storage Gave Up on the Writer Since This Look; the Next One Shows It Once That Is Saved.
                    Err(storage::Error::InvalidInput { .. }) if started.elapsed() < context.settings.read_timeout => {
                        time::sleep(CLAIM_RETRY).await;
                        continue;
                    }
                    Err(error) => return Err(native_error(error)),
                };
                file.finish().await.map_err(native_error)?.into()
            }
            // Storage Gave Up on the Writer; the Artifact Still Closes, So It Never Blocks Export.
            Ok(current) if current.state == UploadState::Abandoned as i32 => salvage(context, &request, &artifact, &current).await?,
            // Publication Finished but Its Final Record Was Lost.
            lookup => {
                let scope = artifact_scope(request.scope.as_ref().unwrap_or(&ArtifactScope::default()))?;
                let item = harmos_runtime::Identifier::new(upload.id.clone())
                    .map_err(|source| Error::Invalid(format!("Close Artifact: {source}")))?;
                match crate::host::evidence::archive::published(context, scope, Some(item), None).await?.pop() {
                    Some(file) => file,
                    // Without a Publication, a Failed Lookup (Usually a Deadline) Is Why the Artifact Stays Open.
                    None => {
                        return Err(lookup.err().unwrap_or_else(|| Error::NotFound("Close Artifact: Restore Its Published File".into())));
                    }
                }
            }
        };
    };
    complete(context, request, artifact, file, &format!("{attempt}/close")).await
}

// Publishes What an Abandoned Upload Still Serves as a New File, Usually Nothing; a Gap Marks Where Its Bytes Stop.
async fn salvage(
    context: &Context, request: &ArtifactsCreateRequest, artifact: &ArtifactMetadata, abandoned: &Upload,
) -> Result<FileReference> {
    let mut bytes = Vec::new();
    let read = durable(context, abandoned, abandoned.durable_length, |data| bytes.extend_from_slice(data));
    if let Err(error) = crate::host::complete("Close Artifact", context.settings.read_timeout, read).await {
        tracing::warn!(artifact = %artifact.artifact_id, %error, "Close Abandoned Artifact: Its Bytes Are Unreadable, So It Closes Empty");
        bytes.clear();
    }
    let scope = artifact_scope(request.scope.as_ref().unwrap_or(&ArtifactScope::default()))?;
    let (_, mut file) = produce(context, &scope, &request.content_type).await?;
    let offset = bytes.len() as u64;
    if !bytes.is_empty() {
        file.write_all(bytes).await.map_err(native_error)?;
    }
    let file = file.finish().await.map_err(native_error)?.into();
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

// A Native Storage Failure.
fn native_error(source: storage::Error) -> Error {
    Error::Storage(source.into())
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
