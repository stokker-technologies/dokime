/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Notes Create

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;
use sha2::{Digest, Sha256};

// Local Imports
use crate::host::storage::administration;
use crate::host::{Context, execution_state};
use crate::{Error, Result};
use dokime_protocol::host::evidence::{AnnotationOwner, NotesCreateRequest, NotesCreateResponse, OperatorNote, annotation_owner_owner};
use dokime_protocol::model::EvidenceScope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Notes/Create";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: NotesCreateRequest) -> Result<NotesCreateResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let value = request.value.as_ref().ok_or_else(|| Error::Invalid("Create Note: Supply Its Writable Value".into()))?;
        if value.message.trim().is_empty() || value.message.len() > context.settings.message_bytes / 2 {
            return Err(Error::Invalid("Create Note: Supply a Bounded Nonempty Message".into()));
        }
        // A Plugin Omitting the Owner Selects Its Own Execution.
        let owner = request.owner.clone().or_else(|| context.caller.is_some().then(AnnotationOwner::default));
        let owner = owner.ok_or_else(|| Error::Invalid("Create Note: Select Its Owner".into()))?;
        if request.request_id.is_empty() {
            return Err(Error::Invalid("Create Note: Supply a Request ID".into()));
        }
        // A Plugin Repeats Its Request IDs in Every Execution, So Its Note Identity Also Names That Execution.
        let identity = match &context.caller {
            Some(caller) => format!("{}/{}", caller.execution, request.request_id),
            None => request.request_id.clone(),
        };
        let _guard = context.administration.lock().await;
        let note_id = crate::host::views::hex(&Sha256::digest(format!("{}/{identity}", context.host.identity().backend_id)));
        let key = format!("note:{note_id}");
        let existing = administration::read(context, &key, &[], None).await?;
        let saved = (!existing.payload.is_empty()).then(|| OperatorNote::decode(existing.payload.as_slice())).transpose()?;
        let scope = scoped(context, &owner).await?;
        if saved.is_none() {
            crate::host::evidence::require_open(context, scope.cycle_id.as_deref(), scope.execution_id.as_deref(), "Write Note").await?;
        }
        let storage_scope = super::storage_scope(&scope)?;
        let note = OperatorNote {
            note_id,
            scope: Some(scope),
            author: Some(context.caller.as_ref().map_or("local-client", |caller| caller.plugin.name.as_str()).into()),
            message: value.message.clone(),
            created_at: saved.and_then(|note| note.created_at).or_else(|| Some(crate::host::projection::timestamp(context.host.now_ns()))),
        };
        let (saved, receipt) =
            administration::replace(context, &key, storage_scope, Vec::new(), &request.request_id, note.encode_to_vec()).await?;
        let note = OperatorNote::decode(saved.payload.as_slice())?;
        if note.scope.as_ref().is_some_and(|scope| scope.execution_id.is_none()) {
            crate::host::sync::ledger::record(context, [crate::host::sync::ledger::Change::note(&note)]).await?;
        }
        Ok(NotesCreateResponse {
            note: Some(note),
            revision: saved.revision,
            receipt: Some(receipt),
        })
    })
    .await
}

/* === Private Functions === */

crate::native::unary!(NotesCreateRequest, NotesCreateResponse, context, "dokime.host.v1.evidence", "Notes", "Create");

// Clients Select Any Owner; a Plugin Writes Only on Its Own Open Execution.
async fn scoped(context: &Context, owner: &AnnotationOwner) -> Result<EvidenceScope> {
    let Some(caller) = &context.caller else {
        return super::owner(context, owner).await;
    };
    caller.check_action_scope(&caller.execution, ID)?;
    let selected = match owner.owner.as_ref().and_then(|owner| owner.kind.as_ref()) {
        None => None,
        Some(annotation_owner_owner::Kind::Execution(selected)) => Some(selected),
        Some(_) => return Err(Error::Permission(format!("{ID}: Select Only the Calling Execution"))),
    };
    let execution = context.resolve_execution(selected.map(|selected| selected.execution_id.as_str()).filter(|id| !id.is_empty()), ID)?;
    let cycle = execution_state::read(context, execution)?.execution.cycle;
    if selected.is_some_and(|selected| !selected.cycle_id.is_empty() && selected.cycle_id != cycle) {
        return Err(Error::Invalid(format!("Create Note: Select Execution {execution} in Its Own Cycle {cycle}")));
    }
    Ok(EvidenceScope {
        cycle_id: Some(cycle),
        execution_id: Some(execution.into()),
        ..Default::default()
    })
}

/* === Tests === */
