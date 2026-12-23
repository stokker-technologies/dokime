/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Archive

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{collections::HashMap, future::Future, io, io::Write, num::NonZeroUsize, pin::Pin, time::Instant};

// Third Party Imports
use arrow_array::{Array, BinaryArray, StringArray, UInt64Array};
use harmos_operations::storage::{
    CreateSnapshot, CreateSnapshotRequest, DeleteSnapshot, DeleteSnapshotRequest, ListRows, ListRowsRequest, RowOutput, Source,
};
use harmos_protocol::model::FileMetadata;
use harmos_protocol::model::FileReference;
use harmos_protocol::model::{History, PageRequest, Position, ReadCut};
use harmos_query::arrow::ArrowBatch;
use harmos_runtime::{Identifier, storage::query::FileSelection};
use prost::Message;

// Local Imports
use crate::host::files::transfer::{NativeReader, Production};
use crate::host::storage::administration;
use crate::{
    Error, Result,
    host::{
        Context, Host,
        executions::{parameters, steps},
    },
};
use dokime_protocol::host::evidence::{AnnotationOwner, AnnotationOwnerOwner, AnnotationSelection, annotation_owner_owner};
use dokime_protocol::host::evidence_subject;
use dokime_protocol::host::{
    ArchivedResult, CycleSummary, EvidenceArchiveRequest, EvidenceArchiveResponse, EvidenceSubject, ExecutionParameterSet,
};
use dokime_protocol::model::origin;
use dokime_storage::persisted::Scope;
use dokime_storage::{ArchivedContent, ArchivedNativeFile, ExecutionState};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Evidence/Archive";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// An Archive Output That Refuses Writes Once the Host Shuts Down, So Copying Evidence Never Holds Its Drain.
struct Stoppable<'a, W> {
    output: W,
    host: &'a dyn Host,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl<W: Write> Write for Stoppable<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.host.shutting_down() {
            return Err(io::Error::other("Freeze Evidence: The Host Stopped; the Next Export Creates It"));
        }
        self.output.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: EvidenceArchiveRequest) -> Result<EvidenceArchiveResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        let subject = request.subject.ok_or_else(|| Error::Invalid("Download Evidence: Select an Execution or Cycle".into()))?;
        let scope = subject_scope(&subject)?;
        let key = format!("archive/{}", crate::host::views::hex(&subject.encode_to_vec()));
        let (mut reply, cut) = crate::host::views::read(context, scope, &key, request.at.as_ref(), async {
            if let Some(evidence_subject::Kind::Cycle(cycle)) = subject.kind.as_ref() {
                return Ok(EvidenceArchiveResponse {
                    file: Some(freeze_cycle(context, cycle).await?),
                    resolved_at: None,
                });
            }
            let Some(evidence_subject::Kind::Execution(execution)) = subject.kind.as_ref() else {
                return Err(Error::Invalid("Download Evidence: Select an Execution".into()));
            };
            Ok(EvidenceArchiveResponse {
                file: Some(freeze(context, execution).await?),
                resolved_at: None,
            })
        })
        .await?;
        reply.resolved_at = Some(cut);
        Ok(reply)
    })
    .await
}

/// The Sealed Execution's Evidence Archive, Built Once After Its Frozen Report by Its Seal or First Export.
pub async fn freeze(context: &Context, execution: &str) -> Result<FileReference> {
    let cut = context.host.store().cut(execution)?;
    if cut.state != ExecutionState::Sealed {
        return Err(Error::Precondition("Download Evidence: Wait Until the Execution Is Sealed".into()));
    }
    // The Report Is Published First, So Building the Archive Only Reads It.
    crate::host::reports::create::freeze(context, execution).await?;
    let key = format!("execution-evidence/{execution}/{}", crate::host::views::hex(&cut.seal));
    let (saved, revision) = administration::message::<FileReference>(context, &key).await?;
    if !revision.is_empty() {
        return Ok(saved);
    }
    // The Host Settles an Admitted Build After a Caller's Deadline Drops Its Receiver, Unless It Stops.
    let (owned, execution) = (context.clone(), execution.to_owned());
    let receiver = crate::host::stoppable_work(context, "Freeze Evidence", async move { build(&owned, &execution, &key).await })?;
    receiver.await.map_err(|_| Error::Cancelled("Freeze Evidence: Reconnect After the Host Stops".into()))?
}

/// The Sealed Cycle's Evidence Archive With Its Report, Built Once by Its First Export.
pub async fn freeze_cycle(context: &Context, cycle: &str) -> Result<FileReference> {
    let saved = crate::host::cycles::stored::get(context, cycle)
        .await?
        .ok_or_else(|| Error::NotFound("Download Evidence: Select an Existing Cycle".into()))?;
    if !saved.sealed {
        return Err(Error::Precondition("Download Evidence: Seal the Cycle First".into()));
    }
    let key = format!("cycle-evidence/{cycle}");
    let (saved, revision) = administration::message::<FileReference>(context, &key).await?;
    if !revision.is_empty() {
        return Ok(saved);
    }
    // The Host Settles an Admitted Build After a Caller's Deadline Drops Its Receiver, Unless It Stops.
    let (owned, cycle) = (context.clone(), cycle.to_owned());
    let receiver = crate::host::stoppable_work(context, "Freeze Evidence", async move {
        let _admitted = owned.archives.admit(&key).await;
        let (saved, revision) = administration::message::<FileReference>(&owned, &key).await?;
        if !revision.is_empty() {
            return Ok(saved);
        }
        let started = Instant::now();
        let report = crate::host::reports::create::cycle(&owned, &cycle)
            .await?
            .file
            .ok_or_else(|| Error::Precondition("Download Evidence: Restore the Cycle's Report".into()))?;
        let subject = EvidenceSubject {
            kind: Some(evidence_subject::Kind::Cycle(cycle.clone())),
        };
        let file = materialize(&owned, subject, Some(report)).await?;
        let file = administration::retain(&owned, &key, Scope::Cycle(&cycle).identifier()?, &file).await?;
        tracing::info!(%cycle, creation_ms = started.elapsed().as_secs_f64() * 1000.0, "Evidence Frozen");
        Ok(file)
    })?;
    receiver.await.map_err(|_| Error::Cancelled("Freeze Evidence: Reconnect After the Host Stops".into()))?
}

fn materialize(
    context: &Context, subject: EvidenceSubject, report: Option<FileReference>,
) -> Pin<Box<dyn Future<Output = Result<FileReference>> + Send + '_>> {
    Box::pin(async move {
        let scope = subject_scope(&subject)?;
        // One Retained Cut Serves Every Native File the Archive Streams, Released Once It Is Published.
        let snapshot = context.storage::<CreateSnapshot>(CreateSnapshotRequest { at: None }).await?;
        let built = build_archive(context, &subject, report, scope, snapshot.resolved_at.clone()).await;
        let released = context.storage::<DeleteSnapshot>(DeleteSnapshotRequest { snapshot: snapshot.snapshot }).await;
        match (built, released) {
            (Err(source), Err(cleanup)) => Err(Error::Invalid(format!("Export Evidence: {source}; Release Its Snapshot: {cleanup}"))),
            (Err(source), Ok(_)) | (Ok(_), Err(source)) => Err(source),
            (Ok(file), Ok(_)) => Ok(file),
        }
    })
}

/* === Private Functions === */

/// Stream the Subject's Archive Straight Into a New Native File, Reading Each Native File It Carries at `at`.
async fn build_archive(
    context: &Context, subject: &EvidenceSubject, report: Option<FileReference>, scope: Identifier, at: Option<ReadCut>,
) -> Result<FileReference> {
    let mut phase = Instant::now();
    let request_id = uuid::Uuid::now_v7().to_string();
    let metadata = FileMetadata {
        id: format!("temporary-evidence/{request_id}"),
        scope: Some(scope.to_string()),
        media_type: "application/zip".into(),
        expected_length: None,
        expected_sha256: None,
    };
    // Each Frozen Report Is Published Before the Archive's Read Snapshot Opens.
    match subject.kind.as_ref() {
        Some(evidence_subject::Kind::Execution(execution)) => {
            let report = crate::host::reports::create::freeze(context, execution)
                .await?
                .file
                .ok_or_else(|| Error::Precondition("Download Evidence: Restore the Frozen Report".into()))?;
            tracing::debug!(phase = "archive_report", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Archive Stage");
            phase = Instant::now();
            let cycle = context.host.store().metadata(execution)?.execution.cycle;
            let mut contents = HashMap::from([(execution.clone(), content(context, execution, at.clone()).await?)]);
            tracing::debug!(phase = "archive_content", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Archive Stage");
            phase = Instant::now();
            inventory(context, &cycle, &mut contents, &mut ArchivedContent::default(), at.clone()).await?;
            tracing::debug!(phase = "archive_inventory", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Archive Stage");
            phase = Instant::now();
            let mut files = contents.remove(execution).unwrap();
            files.report = Some(native_file(context, report, at)?);
            let (store, _read_cancellation) = context.host.store().read_session()?;
            let mut production = Production::create(context, "Publish Evidence Archive", &request_id, metadata).await?;
            let output = &mut Stoppable {
                output: &mut production,
                host: context.host.as_ref(),
            };
            let written = store.write_execution_archive(execution, output, files).map_err(Error::from);
            let file = production.finish(written).await?;
            tracing::debug!(phase = "archive_zip", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Archive Stage");
            Ok(file)
        }
        Some(evidence_subject::Kind::Cycle(cycle)) => {
            let page = NonZeroUsize::new(context.settings.page_items).unwrap();
            let mut files = HashMap::new();
            let mut after = String::new();
            loop {
                let executions = context.host.store().cycle_execution_page(cycle, &after, page)?;
                if executions.is_empty() {
                    break;
                }
                for execution in executions {
                    after = execution.clone();
                    // Freeze First, So the Archive Lists the Report It Carries.
                    let report = crate::host::reports::create::freeze(context, &execution)
                        .await?
                        .file
                        .ok_or_else(|| Error::Precondition("Download Evidence: Restore the Frozen Report".into()))?;
                    let mut content = content(context, &execution, at.clone()).await?;
                    content.report = Some(native_file(context, report, at.clone())?);
                    files.insert(execution.clone(), content);
                }
            }
            let mut owned = ArchivedContent {
                files: native_files(context, Scope::Cycle(cycle).identifier()?, at.clone()).await?,
                ..Default::default()
            };
            inventory(context, cycle, &mut files, &mut owned, at.clone()).await?;
            let report = report.ok_or_else(|| Error::Precondition("Seal Cycle: Materialize Its Report Before Its Archive".into()))?;
            owned.report = Some(native_file(context, report, at)?);
            let summary = crate::host::cycles::stored::get(context, cycle).await?.unwrap_or_else(|| CycleSummary {
                cycle_id: cycle.clone(),
                ..Default::default()
            });
            let (store, _read_cancellation) = context.host.store().read_session()?;
            let mut production = Production::create(context, "Publish Evidence Archive", &request_id, metadata).await?;
            let output = &mut Stoppable {
                output: &mut production,
                host: context.host.as_ref(),
            };
            let written = store.write_cycle_archive(summary, page, output, &mut files, owned).map_err(Error::from);
            let file = production.finish(written).await?;
            tracing::debug!(phase = "archive_zip", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Archive Stage");
            Ok(file)
        }
        None => Err(Error::Invalid("Download Evidence: Select an Execution or Cycle".into())),
    }
}

async fn build(context: &Context, execution: &str, key: &str) -> Result<FileReference> {
    let _admitted = context.archives.admit(execution).await;
    let (saved, revision) = administration::message::<FileReference>(context, key).await?;
    if !revision.is_empty() {
        return Ok(saved);
    }
    let started = Instant::now();
    let subject = EvidenceSubject {
        kind: Some(evidence_subject::Kind::Execution(execution.into())),
    };
    let file = materialize(context, subject, None).await?;
    let file = administration::retain(context, key, Scope::Execution(execution).identifier()?, &file).await?;
    tracing::info!(%execution, creation_ms = started.elapsed().as_secs_f64() * 1000.0, "Evidence Frozen");
    Ok(file)
}

fn subject_scope(subject: &EvidenceSubject) -> Result<Identifier> {
    Ok(match subject.kind.as_ref() {
        Some(evidence_subject::Kind::Execution(execution)) => Scope::Execution(execution),
        Some(evidence_subject::Kind::Cycle(cycle)) => Scope::Cycle(cycle),
        None => return Err(Error::Invalid("Download Evidence: Select an Execution or Cycle".into())),
    }
    .identifier()?)
}

async fn content(context: &Context, execution: &str, at: Option<ReadCut>) -> Result<ArchivedContent> {
    let files = native_files(context, Scope::Execution(execution).identifier()?, at).await?;
    let snapshot = crate::host::execution_state::read(context, execution)?;
    let template_label =
        crate::host::execution_state::template_metadata(&snapshot)?.map(|(_, template)| template.label).filter(|label| !label.is_empty());
    let identity = context.host.identity();
    let store = context.host.store();
    let fixed = store.cut(execution)?;
    let mut result = ArchivedResult {
        outcome: fixed.execution.outcome.clone(),
        ..Default::default()
    };
    // An Execution Another Program Imported Ran No Case, So It Has No Parameters or Criteria.
    if let Some(origin::Kind::PluginRun(_)) = fixed.execution.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
        result.parameters = parameters::response_at(&store, &fixed, ExecutionParameterSet::Inputs as i32)?.parameters;
        result.criteria = steps::response_at(&store, &fixed)?.criteria;
    }
    Ok(ArchivedContent {
        template_label,
        files,
        result,
        host: identity.backend_id,
        ..Default::default()
    })
}

async fn inventory(
    context: &Context, cycle: &str, executions: &mut HashMap<String, ArchivedContent>, owned: &mut ArchivedContent, at: Option<ReadCut>,
) -> Result<()> {
    for mut entry in crate::host::content::scoped_records(context, Some(cycle), None).await? {
        let scope = entry.artifact.as_ref().and_then(|artifact| artifact.scope.as_ref());
        let Some(scope) = scope else {
            continue;
        };
        let execution = scope.execution_id.clone();
        let content = match execution.as_ref() {
            Some(execution) => executions.get_mut(execution),
            None if scope.cycle_id.as_deref() == Some(cycle) => Some(&mut *owned),
            None => None,
        };
        let Some(content) = content else {
            continue;
        };
        // Sealing Closes Every Growing Artifact It Can; One Whose Upload Was Lost Is Archived Without Bytes.
        if entry.upload.is_some() {
            if let Some(execution) = execution.as_deref()
                && context.host.store().metadata(execution)?.state != ExecutionState::Sealed
            {
                return Err(Error::Precondition("Archive Evidence: Seal the Execution So Its Growing Artifacts Close".into()));
            }
            tracing::warn!(?execution, "Archive Evidence: Growing Artifact Never Closed; Archived Without Its Bytes");
            entry.upload = None;
        }
        // Shared Inputs Live Outside the Execution's Native File Inventory.
        if let Some(file) = entry.request.as_ref().and_then(|request| request.file.as_ref())
            && file.metadata.as_ref().and_then(|m| m.scope.as_deref()).is_some_and(|scope| scope.starts_with("root/"))
        {
            content.files.push(native_file(context, file.clone(), at.clone())?);
        }
        content.artifacts.push(entry.encode_to_vec());
    }
    let selection = AnnotationSelection {
        owner: Some(AnnotationOwner {
            owner: Some(AnnotationOwnerOwner {
                kind: Some(annotation_owner_owner::Kind::CycleId(cycle.into())),
            }),
        }),
        include_context: false,
    };
    for note in crate::host::evidence::notes::list::capture(context, Some(selection)).await?.into_iter().flat_map(|page| page.notes) {
        let execution = note.scope.as_ref().and_then(|scope| scope.execution_id.as_ref());
        if let Some(execution) = execution {
            if let Some(content) = executions.get_mut(execution) {
                content.notes.push(note);
            }
        } else {
            owned.notes.push(note);
        }
    }
    Ok(())
}

async fn native_files(context: &Context, scope: Identifier, at: Option<ReadCut>) -> Result<Vec<ArchivedNativeFile>> {
    let mut files = Vec::new();
    for reference in published(context, scope, None, at.clone()).await? {
        // Derived Views and Exports Are Not Source Evidence.
        let item = reference.metadata.as_ref().map_or("", |metadata| metadata.id.as_str());
        if item.starts_with("temporary-evidence/") || item.starts_with("prepared-report/") {
            continue;
        }
        files.push(native_file(context, reference, at.clone())?);
    }
    Ok(files)
}

pub(crate) async fn published(
    context: &Context, scope: Identifier, item: Option<Identifier>, at: Option<ReadCut>,
) -> Result<Vec<FileReference>> {
    let mut files = Vec::new();
    let mut token = String::new();
    loop {
        let page = context
            .storage::<ListRows>(ListRowsRequest {
                source: Some(Source::Files(FileSelection {
                    scope: Some(scope.clone()),
                    item: item.clone(),
                })),
                merge: None,
                transforms: Vec::new(),
                at: at.clone(),
                page: Some(PageRequest {
                    page_size: context.settings.page_items as u32,
                    page_token: token,
                    ..Default::default()
                }),
            })
            .await?;
        for row in page.rows {
            let RowOutput::Batch(bytes) = row else { continue };
            let decoded = ArrowBatch::from_ipc(bytes).map_err(|source| Error::Invalid(format!("Read Native File Inventory: {source}")))?;
            let batch = decoded.as_record_batch();
            let text = |name: &str| -> Result<&StringArray> {
                batch
                    .column_by_name(name)
                    .and_then(|value| value.as_any().downcast_ref::<StringArray>())
                    .ok_or_else(|| Error::Precondition(format!("Read Native File Inventory: Restore Its {name} Column")))
            };
            let number = |name: &str| -> Result<&UInt64Array> {
                batch
                    .column_by_name(name)
                    .and_then(|value| value.as_any().downcast_ref::<UInt64Array>())
                    .ok_or_else(|| Error::Precondition(format!("Read Native File Inventory: Restore Its {name} Column")))
            };
            let binary = |name: &str| -> Result<&BinaryArray> {
                batch
                    .column_by_name(name)
                    .and_then(|value| value.as_any().downcast_ref::<BinaryArray>())
                    .ok_or_else(|| Error::Precondition(format!("Read Native File Inventory: Restore Its {name} Column")))
            };
            for index in 0..batch.num_rows() {
                let expected_length = number("expected_length")?;
                let expected_sha256 = binary("expected_sha256")?;
                files.push(FileReference {
                    position: Some(Position {
                        history: Some(History {
                            store: text("store")?.value(index).into(),
                            epoch: text("epoch")?.value(index).into(),
                        }),
                        sequence: number("position")?.value(index),
                    }),
                    metadata: Some(FileMetadata {
                        id: text("item")?.value(index).into(),
                        scope: Some(scope.to_string()),
                        media_type: text("media_type")?.value(index).into(),
                        expected_length: (!expected_length.is_null(index)).then(|| expected_length.value(index)),
                        expected_sha256: (!expected_sha256.is_null(index)).then(|| expected_sha256.value(index).to_vec()),
                    }),
                    length: number("length")?.value(index),
                    sha256: binary("sha256")?.value(index).to_vec(),
                });
            }
        }
        token = page.next_page_token;
        if token.is_empty() {
            return Ok(files);
        }
    }
}

/// A Native File the Archive Streams From Storage at `at` as It Writes Its Member.
fn native_file(context: &Context, reference: FileReference, at: Option<ReadCut>) -> Result<ArchivedNativeFile> {
    let source = Box::new(NativeReader::new(context, reference.clone(), at)?);
    Ok(ArchivedNativeFile { reference, source })
}

/* === Tests === */

crate::native::unary!(EvidenceArchiveRequest, EvidenceArchiveResponse, context, "dokime.host.v1", "Evidence", "Archive");
