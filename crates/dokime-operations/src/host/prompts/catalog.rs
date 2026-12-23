/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Prompt Catalog

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::PromptInstance;
use dokime_protocol::host::PromptResponse;
use dokime_protocol::host::PromptView;
use dokime_protocol::host::PromptsCreateRequest;
use dokime_protocol::host::PromptsCreateResponse;
use dokime_protocol::model::MapValue;
use dokime_storage::{Evidence, ExecutionSnapshot};
use std::result::Result as StandardResult;

/* === Constants === */

/// The Evidence Kinds a Prompt View Reads: Its Question and the Answers Before the Next One.
pub(crate) const KINDS: [&str; 3] = ["prompt", "answer", "client:answer"];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) fn view(context: &Context, identifier: &str) -> Result<PromptView> {
    let (execution, prompt) =
        identifier.split_once('/').ok_or_else(|| Error::Invalid("Read Prompt: Select an Identifier Returned by ListPending".into()))?;
    if !context.host.store().identifiers()?.iter().any(|id| id == execution) {
        return Err(Error::NotFound("Read Prompt: Select an Existing Execution".into()));
    }
    let (prompt, position) =
        prompt.rsplit_once('/').ok_or_else(|| Error::Invalid("Read Prompt: Use the Complete Pending Prompt Identifier".into()))?;
    let position = position.parse::<u64>().map_err(|_| Error::Invalid("Read Prompt: Use the Returned Question Position".into()))?;
    let snapshot = crate::host::execution_state::evidence_of(context, execution, &KINDS)?;
    let entry = snapshot
        .evidence
        .iter()
        .find(|entry| entry.position == position && entry.kind == "prompt")
        .ok_or_else(|| Error::NotFound("Read Prompt: Select a Question Asked by This Execution".into()))?;
    let question = PromptsCreateRequest::decode(entry.payload.as_slice())?;
    if question.prompt != prompt {
        return Err(Error::NotFound("Read Prompt: Use the Identifier Returned by ListPending".into()));
    }
    project(&snapshot, entry, question, identifier)
}

/// The View of `entry`'s `question` From a Snapshot Holding Its Execution's Prompt and Answer Evidence.
pub(crate) fn project(
    snapshot: &ExecutionSnapshot, entry: &Evidence, question: PromptsCreateRequest, identifier: &str,
) -> Result<PromptView> {
    let (prompt, position) = (question.prompt.as_str(), entry.position);
    let next =
        snapshot.evidence.iter().find(|entry| entry.position > position && entry.kind == "prompt").map_or(u64::MAX, |entry| entry.position);
    let definition = crate::host::projection::prompt_definition(snapshot, &question)?;
    let answer = snapshot
        .evidence
        .iter()
        .rev()
        .filter(|entry| entry.position > position && entry.position < next && (entry.kind == "client:answer" || entry.kind == "answer"))
        .map(|entry| PromptsCreateResponse::decode(entry.payload.as_slice()))
        .collect::<StandardResult<Vec<_>, _>>()?
        .into_iter()
        .find(|answer| answer.prompt == prompt);
    let response = answer.map(|answer| PromptResponse {
        prompt_id: identifier.into(),
        choice: answer.choice,
        accepted: answer.accepted,
        responder: answer.responder,
        submitted_at: answer.submitted_at,
        values: Some(MapValue { values: answer.values }),
    });
    Ok(PromptView {
        prompt: Some(PromptInstance {
            prompt_id: identifier.into(),
            definition: Some(definition),
            scope: Some(crate::host::projection::entry_scope(snapshot, entry)?),
            created_at: Some(crate::host::projection::timestamp(entry.receipt_ns)),
        }),
        response,
        ..Default::default()
    })
}

/* === Private Functions === */

/* === Tests === */
