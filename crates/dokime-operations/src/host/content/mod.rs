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

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::sync::Mutex;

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
    ObjectDefinition, ObjectVersionToken,
    query::{ObjectSelection, ObjectVersions},
};
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use crate::{
    Error, Result,
    host::{Context, files, storage::administration},
};
use dokime_protocol::host::content::{ArtifactsCreateRequest, ArtifactsCreateResponse, ArtifactsMoveRequest, ArtifactsMoveResponse};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState};
use dokime_storage::persisted::{self, Administration, Scope};
use dokime_storage::{Store, StoredArtifact};

/* === Constants === */

/// Scopes Whose Artifacts This Host Keeps Listed at Once; Each New One Forgets the Least Recently Listed.
const LISTED_SCOPES: usize = 16;

/// Each Artifact Record's Marker Sits Under This Prefix, Its Cycle and Its Owning Execution.
const MARKERS: &str = "content/scope/";

/* === Macros === */

/* === Type Aliases === */

/// A Listed Scope's Marker Prefix With Each Artifact's Newest Record Sequence and Record.
type Listed = (String, BTreeMap<String, (String, StoredArtifact)>);

/* === Structs === */

#[derive(Clone, PartialEq, Message)]
pub(crate) struct ArtifactCommit {
    #[prost(bytes = "vec", tag = "1")]
    stored: Vec<u8>,

    #[prost(string, tag = "2")]
    window: String,

    #[prost(string, tag = "3")]
    mutation: String,

    /// The Commit That Created an Artifact Moved Since, So Its Original Request Still Replays.
    #[prost(bytes = "vec", tag = "4")]
    created: Vec<u8>,
}

/// What This Host Knows of Its Artifacts Without Reading Storage: the Newest Record of Each in the Scopes Listed Lately,
/// Kept Current by Every Commit and Forgotten by a Scope Deletion, and the Size of Each Growing Artifact It Writes.
#[derive(Default)]
pub struct Catalog {
    /// The Listed Scopes, Least Recently Listed First.
    listed: tokio::sync::Mutex<VecDeque<Listed>>,
    live: Mutex<HashMap<String, u64>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Catalog {
    /// Forgets Every Listed Scope, So the Next Listing Reads Its Records From Storage Again.
    pub(crate) async fn forget(&self) {
        self.listed.lock().await.clear();
    }

    /// Records a Growing Artifact's Size, or Forgets It Once `None` Closes It.
    pub(crate) fn grown(&self, artifact: &str, length: Option<u64>) {
        let Ok(mut live) = self.live.lock() else { return };
        match length {
            Some(length) => live.insert(artifact.to_owned(), length),
            None => live.remove(artifact),
        };
    }

    /// The Size of a Growing Artifact This Host Writes.
    pub(crate) fn size(&self, artifact: &str) -> Option<u64> {
        self.live.lock().ok()?.get(artifact).copied()
    }

    /// Keeps Each Listed Scope Holding `marker` Current With Its Committed Record.
    async fn committed(&self, marker: &str, stored: &StoredArtifact) {
        let mut listed = self.listed.lock().await;
        let Some((artifact, sequence)) = marker.strip_prefix(MARKERS).and_then(|key| key.rsplit_once('/')) else { return };
        for (_, records) in listed.iter_mut().filter(|(prefix, _)| artifact.starts_with(prefix.as_str())) {
            // An Artifact's Later Records Supersede Its Earlier Ones; a Replaced Record Keeps Its Sequence.
            if records.get(artifact).is_none_or(|(newest, _)| newest.as_str() <= sequence) {
                records.insert(artifact.to_owned(), (sequence.to_owned(), stored.clone()));
            }
        }
    }
}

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
    let scope = context.host.store().file_scope(&metadata.id)?;
    match scope.as_deref().and_then(|scope| scope.split_once('/')) {
        Some(("root", _)) => return Ok(files::default::lookup(context, &file.sha256).await?.as_ref() == Some(file)),
        Some(("execution", execution)) => {
            crate::host::evidence::require_open_execution(context, execution)?;
        }
        Some(("cycle", cycle)) => {
            if crate::host::cycles::stored::get(context, cycle).await?.is_some_and(|cycle| cycle.sealed) {
                return Ok(true);
            }
        }
        _ => return Ok(false),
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
                    any_revision: false,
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

/// The Newest Record of Every Artifact, Those of `cycle` or Only Those `execution` Owns: Read Once in a Scan of Their
/// Scope Markers, Then Kept Listed, So a Listing Costs What It Shows, Never the Scope's History.
pub(crate) async fn scoped_records(context: &Context, cycle: Option<&str>, execution: Option<&str>) -> Result<Vec<StoredArtifact>> {
    let prefix = match (cycle, execution) {
        (Some(cycle), Some(execution)) => format!("{cycle}/{execution}/"),
        (Some(cycle), None) => format!("{cycle}/"),
        (None, _) => String::new(),
    };
    // Holding the Listed Scopes While Scanning Keeps a Commit Landing Meanwhile From Being Lost: It Applies Afterwards.
    let mut listed = context.artifacts.listed.lock().await;
    let held = match listed.iter().position(|(scope, _)| *scope == prefix) {
        Some(index) => listed.remove(index).unwrap(),
        None => {
            let (markers, _) = administration::scan(context, &format!("{MARKERS}{prefix}"), None).await?;
            // Each Record Has a Marker Carrying It; the Scan Orders Them by Key, So an Artifact's Last Marker Is Its Newest Record.
            let mut records = BTreeMap::new();
            for marker in markers {
                let Some((artifact, sequence)) = marker.key.strip_prefix(MARKERS).and_then(|key| key.rsplit_once('/')) else { continue };
                records.insert(artifact.to_owned(), (sequence.to_owned(), decode_artifact(&marker.payload)?));
            }
            (prefix, records)
        }
    };
    let records = held.1.values().map(|(_, stored)| stored.clone()).collect();
    listed.push_back(held);
    if listed.len() > LISTED_SCOPES {
        listed.pop_front();
    }
    Ok(records)
}

pub(crate) async fn attach_artifact(
    context: &Context, mut request: ArtifactsCreateRequest, input: bool,
) -> Result<ArtifactsCreateResponse> {
    let scope = owner(context, &mut request)?;
    if request.content_type.is_empty() {
        request.content_type = crate::host::files::sources::media_type(&request.filename).into();
    }
    let selected = request.scope.clone().unwrap_or_default();
    let reference = request.file.as_ref().ok_or_else(|| Error::Invalid("Create Artifact: Select Published Content".into()))?;
    let file = reference.metadata.as_ref().ok_or_else(|| Error::Invalid("Create Artifact: Select a Named File Reference".into()))?;
    let owner = if input { Scope::Root(&context.host.identity().backend_id).identifier()? } else { scope.clone() };
    if file.scope.as_deref() != Some(owner.as_str()) {
        return Err(Error::Invalid("Create Artifact: Keep Its Native File Within the Selected Evidence Scope".into()));
    }
    let identifier = artifact_identifier(&scope, &request.request_id);
    let key = record_key(&identifier, 0);
    let (mut saved, revision) = administration::message::<ArtifactCommit>(context, &key).await?;
    if !saved.created.is_empty() {
        saved = ArtifactCommit::decode(saved.created.as_slice())?;
    }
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
            caption: request.caption.clone().unwrap_or_default(),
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
    let mut receipt = commit(context, &key, scope, saved, None, &stored, &request.request_id).await?;
    receipt.request_id = request.request_id;
    Ok(ArtifactsCreateResponse {
        artifact: stored.artifact,
        receipt: Some(receipt),
    })
}

/// Gives a Complete Artifact Another Path Within Its Open Owner; Its Identity and Published File Stay as They Are.
pub(crate) async fn move_artifact(context: &Context, request: ArtifactsMoveRequest) -> Result<ArtifactsMoveResponse> {
    let mut stored = artifact(context, &request.name).await?;
    let growing = stored.upload.is_some();
    let metadata = stored.artifact.as_mut().ok_or_else(|| Error::Precondition("Move Artifact: Restore Its Metadata".into()))?;
    let scope = metadata.scope.clone().unwrap_or_default();
    // A Repeated Move Succeeds Even Once Its Owner Ended or Its Writer Continued.
    if metadata.filename == request.filename {
        let receipt = Receipt {
            request_id: request.request_id,
            completed: true,
            ..Default::default()
        };
        return Ok(ArtifactsMoveResponse {
            artifact: stored.artifact,
            receipt: Some(receipt),
        });
    }
    crate::host::evidence::require_open(context, scope.cycle_id.as_deref(), scope.execution_id.as_deref(), "Move Artifact").await?;
    if growing {
        return Err(Error::Precondition("Move Artifact: Wait Until It Stops Growing".into()));
    }
    let siblings = scoped_records(context, scope.cycle_id.as_deref(), Some(scope.execution_id.as_deref().unwrap_or_default())).await?;
    let mut others = siblings.iter().filter_map(|other| other.artifact.as_ref()).filter(|other| other.artifact_id != request.name);
    if others.any(|other| clashes(&other.filename, &request.filename)) {
        return Err(Error::Conflict("Move Artifact: Choose Another Name; This Folder Already Has One Like It".into()));
    }
    metadata.filename = request.filename;
    // The Newest Record Holds the Artifact, So It Is the One Replaced.
    let (closing, revision) = administration::message::<ArtifactCommit>(context, &record_key(&request.name, 1)).await?;
    let (sequence, previous, revision) = if revision.is_empty() {
        let (opening, revision) = administration::message::<ArtifactCommit>(context, &record_key(&request.name, 0)).await?;
        ("0", opening, revision)
    } else {
        ("1", closing, revision)
    };
    let key = format!("content/artifact/{}/{sequence}", request.name);
    let bytes = NonZeroUsize::new(context.settings.message_bytes).unwrap();
    let (_, marker, _) = administration::get_object::<Administration>(context, &scope_key(&stored, sequence), None).await?;
    let expected = [administration::token(&revision, bytes)?, administration::token(&marker, bytes)?];
    let mutation = files::transfer::mutation(context, &key, &request.request_id).await?;
    let saved = ArtifactCommit {
        stored: stored.encode_to_vec(),
        window: mutation.window.to_string(),
        mutation: mutation.key.to_string(),
        created: if previous.created.is_empty() { previous.encode_to_vec() } else { previous.created },
    };
    let mut receipt = commit(context, &key, artifact_scope(&scope)?, Some(saved), Some(expected), &stored, &request.request_id).await?;
    receipt.request_id = request.request_id;
    Ok(ArtifactsMoveResponse {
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
        caption: (!artifact.caption.is_empty()).then(|| artifact.caption.clone()),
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
    commit(context, &key, artifact_scope(&scope)?, None, None, &stored, request_id).await.map(|_| ())
}

/// Records `file` as the Whole Content of the Execution Artifact Named `filename`, Keeping Only Its Latest Version.
///
/// Each name has one artifact: its first version adds the record, a later one replaces the record and its scope marker in
/// one mutation, so readers always see one complete version, and only then deletes the file it replaced. A failed record
/// deletes the new file instead.
pub(crate) async fn overwrite(
    context: &Context, scope: ArtifactScope, filename: &str, content_type: &str, file: FileReference,
) -> Result<ArtifactMetadata> {
    let mut request = ArtifactsCreateRequest {
        file: Some(file.clone()),
        scope: Some(scope),
        filename: filename.into(),
        content_type: content_type.into(),
        request_id: format!("overwrite/{filename}"),
        ..Default::default()
    };
    let owner = owner(context, &mut request)?;
    let identifier = artifact_identifier(&owner, &request.request_id);
    let key = record_key(&identifier, 0);
    let version = format!("{}/{}", request.request_id, uuid::Uuid::now_v7());
    let mut artifact = ArtifactMetadata {
        artifact_id: identifier,
        upload_id: file.metadata.as_ref().map(|metadata| metadata.id.clone()).unwrap_or_default(),
        scope: request.scope.clone(),
        filename: request.filename.clone(),
        content_type: Some(request.content_type.clone()),
        size_bytes: file.length,
        sha256: crate::host::views::hex(&file.sha256),
        state: ArtifactState::Complete as i32,
        created_at: Some(crate::host::projection::timestamp(context.host.now_ns())),
        ..Default::default()
    };
    let recorded = async {
        let _guard = context.administration.lock().await;
        // An Artifact Moved Since Keeps Its Place.
        match self::artifact(context, &artifact.artifact_id).await {
            Ok(stored) => artifact.filename = stored.artifact.map(|artifact| artifact.filename).unwrap_or_default(),
            Err(Error::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
        let selected = request.scope.clone().unwrap_or_default();
        let stored = StoredArtifact {
            request: Some(request),
            artifact: Some(artifact.clone()),
            upload: None,
        };
        crate::host::evidence::require_open(context, selected.cycle_id.as_deref(), selected.execution_id.as_deref(), "Overwrite Artifact")
            .await?;
        let replaced = record(context, &key, owner, &stored, &version).await?;
        Ok(replaced.and_then(|replaced| replaced.request).and_then(|request| request.file))
    }
    .await;
    // A Failed Record May Still Have Landed, So the New File Goes Only When the Record Does Not Name It.
    let (released, failure) = match recorded {
        Ok(replaced) => (replaced, None),
        Err(error) => {
            let named = names(context, &artifact.artifact_id, &artifact.upload_id).await;
            ((!named).then_some(file), Some(error))
        }
    };
    if let Some(released) = released
        && let Err(error) = files::delete::release(context, released, &format!("{version}/release")).await
    {
        tracing::warn!(artifact = %artifact.artifact_id, %error, "Overwrite Artifact: Release the File It No Longer Records");
    }
    failure.map_or(Ok(artifact), Err)
}

/* === Private Functions === */

/// Binds an Execution Artifact to Its Own Cycle and Returns the Storage Scope That Owns It.
pub(crate) fn owner(context: &Context, request: &mut ArtifactsCreateRequest) -> Result<Identifier> {
    if let Some(selected) = request.scope.as_mut()
        && let Some(execution) = selected.execution_id.as_deref()
    {
        let cycle = context.host.store().metadata(execution)?.execution.cycle;
        if selected.cycle_id.as_ref().is_some_and(|selected| selected != &cycle) {
            return Err(Error::Invalid("Create Artifact: Select the Execution in Its Own Cycle".into()));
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

/// Each Record's Marker Sits Under Its Artifact's Cycle and Owning Execution, Numbered Like the Record, So a Scope Lists
/// Its Artifacts' Records by Prefix.
fn scope_key(stored: &StoredArtifact, sequence: &str) -> String {
    let scope = stored.request.as_ref().and_then(|request| request.scope.clone()).unwrap_or_default();
    let artifact = stored.artifact.as_ref().map_or("", |artifact| artifact.artifact_id.as_str());
    format!("{MARKERS}{}/{}/{artifact}/{sequence}", scope.cycle_id.unwrap_or_default(), scope.execution_id.unwrap_or_default())
}

/// Adds or Replaces the Artifact Record at `key` With Its Scope Marker in One Mutation; Returns the Record It Replaced.
pub(crate) async fn record(
    context: &Context, key: &str, scope: Identifier, stored: &StoredArtifact, request_id: &str,
) -> Result<Option<StoredArtifact>> {
    let (saved, revision) = administration::message::<ArtifactCommit>(context, key).await?;
    if revision.is_empty() {
        commit(context, key, scope, None, None, stored, request_id).await?;
        return Ok(None);
    }
    let replaced = decode_artifact(&saved.stored)?;
    let bytes = NonZeroUsize::new(context.settings.message_bytes).unwrap();
    let sequence = key.rsplit('/').next().unwrap_or_default();
    let (_, marker, _) = administration::get_object::<Administration>(context, &scope_key(stored, sequence), None).await?;
    let expected = [administration::token(&revision, bytes)?, administration::token(&marker, bytes)?];
    commit(context, key, scope, None, Some(expected), stored, request_id).await?;
    Ok(Some(replaced))
}

/// Whether an Artifact's Newest Record Names Content `id`; One That Cannot Be Read Counts as Naming It, So Cleanup After a
/// Failed Record Never Deletes What the Record May Have Kept.
pub(crate) async fn names(context: &Context, identifier: &str, id: &str) -> bool {
    match artifact(context, identifier).await {
        Ok(stored) => {
            let file = stored.request.and_then(|request| request.file).and_then(|file| file.metadata).is_some_and(|file| file.id == id);
            file || stored.upload.is_some_and(|upload| upload.id == id)
        }
        Err(Error::NotFound(_)) => false,
        Err(_) => true,
    }
}

/// Adds One Artifact Record With the Scope Marker Carrying It, or Replaces Both at Their `expected` Revisions, and Signals
/// the Runtime Change; Replaying Its Saved Commit Returns the Original Receipt.
pub(crate) async fn commit(
    context: &Context, key: &str, scope: Identifier, saved: Option<ArtifactCommit>, expected: Option<[ObjectVersionToken; 2]>,
    stored: &StoredArtifact, request_id: &str,
) -> Result<Receipt> {
    // A Replayed Creation Says Nothing About Where the Artifact Is Now.
    let replayed = saved.is_some() && expected.is_none();
    let mut saved = match saved {
        Some(saved) => saved,
        None => {
            let mutation = files::transfer::mutation(context, key, request_id).await?;
            ArtifactCommit {
                stored: stored.encode_to_vec(),
                window: mutation.window.to_string(),
                mutation: mutation.key.to_string(),
                created: Vec::new(),
            }
        }
    };
    let mutation = MutationId {
        window: Identifier::new(saved.window.clone()).map_err(|source| Error::Invalid(format!("Record Artifact: {source}")))?,
        key: Identifier::new(saved.mutation.clone()).map_err(|source| Error::Invalid(format!("Record Artifact: {source}")))?,
    };
    let bound = NonZeroUsize::new(context.settings.message_bytes).unwrap();
    let marker = Administration {
        key: scope_key(stored, key.rsplit('/').next().unwrap_or_default()),
        scope: scope.clone(),
        payload: saved.stored.clone(),
    };
    let items = |object: &Administration| {
        [object, &marker]
            .into_iter()
            .enumerate()
            .map(|(index, object)| {
                let value =
                    persisted::catalog().encode(object, bound).map_err(|source| Error::Invalid(format!("Record Artifact: {source}")))?;
                Ok(match &expected {
                    Some(expected) => MutationItem::Set { expected: expected[index].clone(), value },
                    None => MutationItem::Create(value),
                })
            })
            .collect::<Result<Vec<_>>>()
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
    let mutated = async {
        match context.storage::<Mutate>(native.clone()).await {
            Err(source) if files::transfer::expired(&source) => {
                let mutation = files::transfer::mutation(context, key, request_id).await?;
                saved.window = mutation.window.to_string();
                saved.mutation = mutation.key.to_string();
                native.items = items(&Administration { payload: saved.encode_to_vec(), ..object })?;
                native.mutation = Some(mutation);
                context.storage::<Mutate>(native).await
            }
            response => response,
        }
    }
    .await;
    let response = match mutated {
        Ok(response) if !matches!(response.outcome, CompoundOutcome::Conflict { .. }) => response,
        failed => {
            // A Failed Commit May Still Have Landed, So Listings Read Its Scope Again.
            context.artifacts.forget().await;
            return Err(failed.err().unwrap_or_else(|| Error::Conflict("Record Artifact: Refresh the Artifact Before Saving".into())));
        }
    };
    if !replayed {
        context.artifacts.committed(&marker.key, stored).await;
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

// Whether Two Paths Cannot Unpack Side by Side: the Same Name but for Case, or a File Where the Other Needs a Folder.
fn clashes(left: &str, right: &str) -> bool {
    let [left, right] = [left, right].map(|path| path.replace('\\', "/").to_lowercase());
    let within = |path: &str, folder: &str| path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    within(&left, &right) || within(&right, &left)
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
    use super::{clashes, same_file};
    use harmos_protocol::model::{FileMetadata, FileReference, History, Position};

    #[test]
    fn paths_that_cannot_unpack_side_by_side_clash() {
        for (left, right) in [("a.txt", "A.txt"), ("logs", "Logs/a.txt"), ("logs\\a.txt", "logs")] {
            assert!(clashes(left, right) && clashes(right, left), "{left} {right}");
        }
        assert!(!clashes("logs/a.txt", "logs2/a.txt") && !clashes("logs", "logs.txt"));
    }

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
