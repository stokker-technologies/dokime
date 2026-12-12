/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

pub mod artifacts;
pub mod growing;
pub mod transfer;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::num::NonZeroUsize;

// Third Party Imports
use arrow_array::{Array, BinaryArray, StringArray, StructArray};
use harmos_operations::storage::{
    CompoundOutcome, ListRows, ListRowsRequest, Mutate, MutateRequest, MutationId, MutationItem, RowOutput, Source,
};
use harmos_protocol::model::{FileReference, PageRequest, Receipt};
use harmos_query::arrow::ArrowBatch;
use harmos_query::scalar::ScalarValue;
use harmos_query::transform::{
    Transform,
    expression::Contains,
    filter::{Clause, Compare, Condition, Filter, Term},
};
use harmos_runtime::Identifier;
use harmos_runtime::storage::{
    ObjectDefinition,
    query::{FileSelection, ObjectSelection, ObjectVersions},
};
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use crate::{
    Error, Result,
    host::{Context, files, storage::administration},
};
use dokime_protocol::host::CyclePhase;
use dokime_protocol::host::content::{ArtifactsCreateRequest, ArtifactsCreateResponse};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState};
use dokime_storage::persisted::{self, Administration, Scope};
use dokime_storage::{ExecutionState, Store, StoredArtifact};

/* === Constants === */

const SCOPES_INDEXED: &str = "content/scopes-indexed";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, PartialEq, Message)]
pub(crate) struct ArtifactCommit {
    #[prost(bytes = "vec", tag = "1")]
    stored: Vec<u8>,

    #[prost(string, tag = "2")]
    window: String,

    #[prost(string, tag = "3")]
    mutation: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn validate_store(store: &Store) -> Result<()> {
    if store.has_incompatible_content()? {
        return Err(Error::Precondition(
            "Open Content Storage: Select a Fresh Storage Root; This Root Uses Incompatible File Objects".into(),
        ));
    }
    Ok(())
}

pub async fn validate_root(context: &Context) -> Result<()> {
    let (entries, _) = administration::scan(context, "artifact/", None).await?;
    if !entries.is_empty() {
        return Err(Error::Precondition(
            "Open Artifact Storage: Select a Fresh Storage Root; This Root Uses Incompatible Artifact Objects".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn retained(context: &Context, file: &FileReference) -> Result<bool> {
    let metadata = file.metadata.as_ref().ok_or_else(|| Error::Invalid("Delete File: Supply Its Stored Identifier".into()))?;
    let item = Identifier::new(metadata.id.clone()).map_err(|source| Error::Invalid(format!("Delete File: {source}")))?;
    let mut token = String::new();
    let mut at = None;
    let mut execution_owned = false;
    loop {
        let response = context
            .storage::<ListRows>(ListRowsRequest {
                source: Some(Source::Files(FileSelection { scope: None, item: Some(item.clone()) })),
                merge: None,
                transforms: Vec::new(),
                at,
                page: Some(PageRequest {
                    page_size: context.settings.page_items as u32,
                    page_token: token,
                    ..Default::default()
                }),
            })
            .await?;
        at = response.resolved_at;
        for row in response.rows {
            let RowOutput::Batch(bytes) = row else { continue };
            let page = ArrowBatch::from_ipc(bytes).map_err(|source| Error::Invalid(format!("Delete File: {source}")))?;
            let scopes = page
                .as_record_batch()
                .column_by_name("scope")
                .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                .ok_or_else(|| Error::Precondition("Delete File: Restore Its Stored Scope".into()))?;
            for scope in scopes.iter().flatten() {
                let Some((kind, owner)) = scope.split_once('/') else { continue };
                let sealed = match kind {
                    "cycle" | "cycle-seal" => crate::host::cycles::stored::get(context, owner)
                        .await?
                        .is_some_and(|cycle| cycle.sealed || cycle.phase == CyclePhase::Sealing as i32),
                    "execution" => context.host.store().metadata(owner)?.state != ExecutionState::Open,
                    _ => false,
                };
                if sealed {
                    return Ok(true);
                }
                execution_owned |= kind == "execution" || kind == "cycle";
            }
        }
        token = response.next_page_token;
        if token.is_empty() {
            break;
        }
    }
    // Execution and Cycle Files Can Be Attached to Evidence.
    if !execution_owned {
        return Ok(false);
    }
    let schema =
        ObjectDefinition::of::<Administration>().schema().map_err(|source| Error::Invalid(format!("Check Retained Files: {source}")))?;
    let mut token = String::new();
    let mut at = None;
    let mut retained = false;
    loop {
        let response = context
            .storage::<ListRows>(ListRowsRequest {
                source: Some(Source::Objects(ObjectSelection {
                    schema: Some(schema.clone()),
                    key: None,
                    versions: ObjectVersions::Revisions,
                })),
                merge: None,
                transforms: vec![
                    Transform::Contains(Contains {
                        field: "payload.key".into(),
                        name: "retained_content".into(),
                        value: ScalarValue::Text("content/".into()),
                    }),
                    Transform::Filter(Filter {
                        clauses: vec![Clause {
                            terms: vec![Term {
                                field: "retained_content".into(),
                                condition: Condition::Compare {
                                    op: Compare::Eq,
                                    value: ScalarValue::Bool(true),
                                },
                                negate: false,
                            }],
                        }],
                    }),
                ],
                at,
                page: Some(PageRequest {
                    page_size: context.settings.page_items as u32,
                    page_token: token,
                    ..Default::default()
                }),
            })
            .await?;
        at = response.resolved_at;
        for row in response.rows {
            let RowOutput::Batch(bytes) = row else { continue };
            let page = ArrowBatch::from_ipc(bytes).map_err(|source| Error::Invalid(format!("Check Retained Files: {source}")))?;
            let payload = page
                .as_record_batch()
                .column_by_name("payload")
                .and_then(|column| column.as_any().downcast_ref::<StructArray>())
                .ok_or_else(|| Error::Precondition("Check Retained Files: Restore Its Administration Payload".into()))?;
            let keys = payload
                .column_by_name("key")
                .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                .ok_or_else(|| Error::Precondition("Check Retained Files: Restore Its Administration Keys".into()))?;
            let values = payload
                .column_by_name("payload")
                .and_then(|column| column.as_any().downcast_ref::<BinaryArray>())
                .ok_or_else(|| Error::Precondition("Check Retained Files: Restore Its Administration Values".into()))?;
            for index in 0..keys.len() {
                if keys.is_null(index) || values.is_null(index) {
                    return Err(Error::Precondition("Check Retained Files: Restore Its Complete Administration Object".into()));
                }
                if !keys.value(index).starts_with("content/artifact/") {
                    continue;
                }
                // A Growing Record Names Only Its Live Upload; Its Complete Record Names the Published File.
                let saved = ArtifactCommit::decode(values.value(index))?;
                let Some(reference) = decode_artifact(&saved.stored)?.request.and_then(|request| request.file) else {
                    continue;
                };
                if same_file(&reference, file) {
                    retained = true;
                }
            }
        }
        token = response.next_page_token;
        if token.is_empty() {
            return Ok(retained);
        }
    }
}

/// The Newest Record of One Artifact.
pub async fn artifact(context: &Context, identifier: &str) -> Result<StoredArtifact> {
    // An Artifact Holds Its Opening Record and at Most the Record That Closes It, Each Read by Its Key.
    for sequence in [1, 0] {
        let (saved, revision) = administration::message::<ArtifactCommit>(context, &record_key(identifier, sequence)).await?;
        if !revision.is_empty() {
            return decode_artifact(&saved.stored);
        }
    }
    Err(Error::NotFound("Read Artifact: Select a Committed Artifact Identifier".into()))
}

/// The Newest Record of Every Artifact.
pub async fn artifact_records(context: &Context) -> Result<Vec<StoredArtifact>> {
    let (entries, _) = administration::scan(context, "content/artifact/", None).await?;
    // Records Are Only Ever Added; the Scan Orders Them by Key, So the Last Record of Each Artifact Is Its Newest.
    let mut newest = BTreeMap::new();
    for entry in entries {
        let Some((artifact, _)) = entry.key.strip_prefix("content/artifact/").and_then(|key| key.split_once('/')) else {
            return Err(Error::Precondition(
                "Open Artifact Storage: Select a Fresh Storage Root; This Root Keeps Artifacts Without Their Record Sequence".into(),
            ));
        };
        newest.insert(artifact.to_owned(), ArtifactCommit::decode(entry.payload.as_slice())?.stored);
    }
    newest.into_values().map(|payload| decode_artifact(&payload)).collect()
}

/// The Newest Record of Every Artifact in `cycle`, or Only Those `execution` Owns, Found Through Their Scope Markers.
pub(crate) async fn scoped_records(context: &Context, cycle: &str, execution: Option<&str>) -> Result<Vec<StoredArtifact>> {
    let prefix = match execution {
        Some(execution) => format!("content/scope/{cycle}/{execution}/"),
        None => format!("content/scope/{cycle}/"),
    };
    let (markers, _) = administration::scan(context, &prefix, None).await?;
    let mut records = Vec::with_capacity(markers.len());
    for marker in markers {
        records.push(artifact(context, marker.key.rsplit('/').next().unwrap_or_default()).await?);
    }
    Ok(records)
}

/// Gives Every Artifact a Root Saved Before Scope Markers Its Marker, Once and Additively, So Scoped Lists Find It.
pub(crate) async fn index_scopes(context: &Context, records: &[StoredArtifact]) -> Result<()> {
    let root = Scope::Root(&context.host.identity().backend_id).identifier()?;
    if !administration::message::<()>(context, SCOPES_INDEXED).await?.1.is_empty() {
        return Ok(());
    }
    for stored in records {
        let scope = stored.request.as_ref().and_then(|request| request.scope.as_ref()).cloned().unwrap_or_default();
        administration::retain(context, &scope_key(stored), artifact_scope(&scope)?, &()).await?;
    }
    administration::retain(context, SCOPES_INDEXED, root, &()).await
}

pub async fn attach_artifact(context: &Context, mut request: ArtifactsCreateRequest) -> Result<ArtifactsCreateResponse> {
    let scope = owner(context, &mut request)?;
    let selected = request.scope.clone().unwrap_or_default();
    let reference = request.file.as_ref().ok_or_else(|| Error::Invalid("Create Artifact: Select Published Content".into()))?;
    let file = reference.metadata.as_ref().ok_or_else(|| Error::Invalid("Create Artifact: Select a Named File Reference".into()))?;
    if file.scope.as_deref() != Some(scope.as_str()) {
        return Err(Error::Invalid("Create Artifact: Keep Its Native File Within the Selected Evidence Scope".into()));
    }
    let identifier = artifact_identifier(&scope, &request.request_id);
    let key = record_key(&identifier, 0);
    let (saved, revision) = administration::message::<ArtifactCommit>(context, &key).await?;
    let (saved, stored) = if revision.is_empty() {
        crate::host::evidence::require_open(context, selected.cycle_id.as_deref(), selected.execution_id.as_deref(), "Create Artifact")
            .await?;
        let artifact = ArtifactMetadata {
            artifact_id: identifier,
            upload_id: file.id.clone(),
            scope: request.scope.clone(),
            filename: request.filename.clone(),
            content_type: Some(request.content_type.clone()),
            size_bytes: reference.length,
            sha256: crate::host::views::hex(&reference.sha256),
            state: ArtifactState::Complete as i32,
            created_at: Some(crate::host::projection::timestamp(context.host.now_ns())),
        };
        let stored = StoredArtifact {
            request: Some(request.clone()),
            artifact: Some(artifact),
            upload: None,
        };
        (None, stored)
    } else {
        let stored = decode_artifact(&saved.stored)?;
        (Some(saved), stored)
    };
    if stored.request.as_ref().map(crate::host::paging::bytes) != Some(crate::host::paging::bytes(&request)) {
        return Err(Error::Conflict("Create Artifact: Use a New Request ID for Changed Content or Metadata".into()));
    }
    let mut receipt = commit(context, &key, scope, saved, &stored, &request.request_id).await?;
    receipt.request_id = request.request_id;
    Ok(ArtifactsCreateResponse {
        artifact: stored.artifact,
        receipt: Some(receipt),
    })
}

/// Whether an Artifact Already Has Its First Record, as an Earlier Import of Its Execution Leaves It.
pub(crate) async fn artifact_recorded(context: &Context, identifier: &str) -> Result<bool> {
    let (_, revision) = administration::message::<ArtifactCommit>(context, &record_key(identifier, 0)).await?;
    Ok(!revision.is_empty())
}

/// Records an Imported Execution's Artifact Over Its Republished File.
pub(crate) async fn restore_artifact(context: &Context, mut stored: StoredArtifact, file: FileReference, request_id: &str) -> Result<()> {
    let artifact = stored.artifact.clone().ok_or_else(|| Error::Invalid("Import Artifact: Restore Its Metadata".into()))?;
    let key = record_key(&artifact.artifact_id, 0);
    let scope = artifact.scope.clone().ok_or_else(|| Error::Invalid("Import Artifact: Restore Its Scope".into()))?;
    let request = stored.request.get_or_insert_with(|| ArtifactsCreateRequest {
        scope: Some(scope.clone()),
        filename: artifact.filename.clone(),
        content_type: artifact.content_type.clone().unwrap_or_default(),
        request_id: request_id.to_owned(),
        ..Default::default()
    });
    let upload = file.metadata.as_ref().map(|metadata| metadata.id.clone()).unwrap_or_default();
    request.file = Some(file);
    stored.upload = None;
    if let Some(metadata) = stored.artifact.as_mut() {
        metadata.upload_id = upload;
        metadata.state = ArtifactState::Complete as i32;
    }
    commit(context, &key, artifact_scope(&scope)?, None, &stored, request_id).await.map(|_| ())
}

/* === Private Functions === */

/// Binds an Execution Artifact to Its Own Cycle and Returns the Storage Scope That Owns It.
pub(crate) fn owner(context: &Context, request: &mut ArtifactsCreateRequest) -> Result<Identifier> {
    if let Some(selected) = request.scope.as_mut()
        && let Some(execution) = selected.execution_id.as_deref()
    {
        let cycle = context.host.store().metadata(execution)?.execution.cycle;
        if selected.cycle_id.as_ref().is_some_and(|selected| selected != &cycle) {
            return Err(Error::Invalid(format!("Create Artifact: Select Execution {execution} in Its Own Cycle {cycle}")));
        }
        selected.cycle_id = Some(cycle);
    }
    let selected = request.scope.as_ref().ok_or_else(|| Error::Invalid("Create Artifact: Select Its Execution or Cycle Scope".into()))?;
    artifact_scope(selected)
}

pub(crate) fn artifact_identifier(scope: &Identifier, request_id: &str) -> String {
    crate::host::views::hex(&Sha256::digest(format!("{}/{scope}/{request_id}", artifacts::create::ID)))
}

/// Each Artifact Keeps Its Append-Only Records Under One Prefix, Numbered in the Order They Are Added.
pub(crate) fn record_key(identifier: &str, sequence: u32) -> String {
    format!("content/artifact/{identifier}/{sequence}")
}

/// Each Artifact's Marker Sits Under Its Cycle and Owning Execution, So a Scope Lists Its Artifacts by Prefix.
fn scope_key(stored: &StoredArtifact) -> String {
    let scope = stored.request.as_ref().and_then(|request| request.scope.clone()).unwrap_or_default();
    let artifact = stored.artifact.as_ref().map_or("", |artifact| artifact.artifact_id.as_str());
    format!("content/scope/{}/{}/{artifact}", scope.cycle_id.unwrap_or_default(), scope.execution_id.unwrap_or_default())
}

/// Adds One Artifact Record, the First With Its Scope Marker, and Signals the Runtime Change; Replaying Its Saved Commit
/// Returns the Original Receipt.
pub(crate) async fn commit(
    context: &Context, key: &str, scope: Identifier, saved: Option<ArtifactCommit>, stored: &StoredArtifact, request_id: &str,
) -> Result<Receipt> {
    let mut saved = match saved {
        Some(saved) => saved,
        None => {
            let mutation = files::transfer::mutation(context, key, request_id).await?;
            ArtifactCommit {
                stored: stored.encode_to_vec(),
                window: mutation.window.to_string(),
                mutation: mutation.key.to_string(),
            }
        }
    };
    let mutation = MutationId {
        window: Identifier::new(saved.window.clone()).map_err(|source| Error::Invalid(format!("Record Artifact: {source}")))?,
        key: Identifier::new(saved.mutation.clone()).map_err(|source| Error::Invalid(format!("Record Artifact: {source}")))?,
    };
    let bound = NonZeroUsize::new(context.settings.message_bytes).unwrap();
    let first = stored.artifact.as_ref().is_some_and(|artifact| key == record_key(&artifact.artifact_id, 0));
    let marker = first.then(|| Administration {
        key: scope_key(stored),
        scope: scope.clone(),
        payload: Vec::new(),
    });
    let items = |object: &Administration| {
        std::iter::once(object)
            .chain(&marker)
            .map(|object| persisted::catalog().encode(object, bound).map(MutationItem::Create))
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|source| Error::Invalid(format!("Record Artifact: {source}")))
    };
    let object = Administration {
        key: key.to_owned(),
        scope,
        payload: saved.encode_to_vec(),
    };
    let mut native = MutateRequest {
        mutation: Some(mutation),
        items: items(&object)?,
    };
    let response = match context.storage::<Mutate>(native.clone()).await {
        Err(source) if files::transfer::expired(&source) => {
            let mutation = files::transfer::mutation(context, key, request_id).await?;
            saved.window = mutation.window.to_string();
            saved.mutation = mutation.key.to_string();
            native.items = items(&Administration { payload: saved.encode_to_vec(), ..object })?;
            native.mutation = Some(mutation);
            context.storage::<Mutate>(native).await?
        }
        response => response?,
    };
    if matches!(response.outcome, CompoundOutcome::Conflict { .. }) {
        return Err(Error::Conflict("Record Artifact: Refresh the Artifact Before Saving".into()));
    }
    context.host.signal_change();
    response.receipt.ok_or_else(|| Error::Precondition("Record Artifact: Return Its Durable Receipt".into()))
}

pub(crate) fn artifact_scope(scope: &ArtifactScope) -> Result<Identifier> {
    if scope.case_id.is_some() {
        return Err(Error::Invalid("Artifact: Select an Execution or Cycle Owner".into()));
    }
    if let Some(execution) = scope.execution_id.as_deref() {
        return Ok(Scope::Execution(execution).identifier()?);
    }
    if let Some(cycle) = scope.cycle_id.as_deref() {
        return Ok(Scope::Cycle(cycle).identifier()?);
    }
    Err(Error::Invalid("Artifact: Select an Execution or Cycle Owner".into()))
}

pub(crate) fn decode_artifact(payload: &[u8]) -> Result<StoredArtifact> {
    let stored = StoredArtifact::decode(payload)?;
    let published = stored.request.as_ref().and_then(|request| request.file.as_ref()).is_some();
    if stored.artifact.is_none() || published == stored.upload.is_some() {
        return Err(Error::Precondition("Read Artifact: Restore Its Committed Metadata and Its Published File or Live Upload".into()));
    }
    Ok(stored)
}

fn same_file(left: &FileReference, right: &FileReference) -> bool {
    let identity = left.metadata.as_ref().zip(right.metadata.as_ref()).is_some_and(|(left, right)| left.id == right.id);
    let history = left
        .position
        .as_ref()
        .and_then(|position| position.history.as_ref())
        .zip(right.position.as_ref().and_then(|position| position.history.as_ref()))
        .is_some_and(|(left, right)| left == right);
    identity && history
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::same_file;
    use harmos_protocol::model::{FileMetadata, FileReference, History, Position};

    #[test]
    fn retention_uses_store_identity_even_when_a_caller_changes_file_metadata() {
        let reference = FileReference {
            metadata: Some(FileMetadata {
                id: "evidence".into(),
                media_type: "text/plain".into(),
                ..Default::default()
            }),
            position: Some(Position {
                history: Some(History {
                    store: "root".into(),
                    epoch: "epoch".into(),
                }),
                sequence: 3,
            }),
            ..Default::default()
        };
        let mut altered = reference.clone();
        altered.metadata.as_mut().unwrap().media_type = "application/octet-stream".into();
        assert!(same_file(&reference, &altered));
        altered.position.as_mut().unwrap().history.as_mut().unwrap().epoch = "another-epoch".into();
        assert!(!same_file(&reference, &altered));
        assert!(!same_file(&reference, &FileReference::default()));
    }
}
