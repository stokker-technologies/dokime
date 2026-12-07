/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Prompts List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeSet;

// Third Party Imports
use prost::Message;

// Local Imports
use crate::host::prompts::catalog;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::PromptsCreateRequest;
use dokime_protocol::host::PromptsListRequest;
use dokime_protocol::host::PromptsListResponse;
use dokime_storage::persisted::Scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Prompts/List";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: PromptsListRequest) -> Result<PromptsListResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        crate::host::views::continuation(request.page.as_ref(), request.at.as_ref())?;
        if request.pending_only && request.page.is_some() {
            return Err(Error::Invalid("List Prompts: Pending Prompts Return Whole Without Page Controls".into()));
        }
        let key = format!("prompts/{}/{:?}/{:?}/{}", request.parent, request.cycle_id, request.execution_id, request.pending_only);
        let owner = if let Some(execution) = &request.execution_id {
            Scope::Execution(execution).identifier()?
        } else if !request.parent.is_empty() {
            Scope::Execution(&request.parent).identifier()?
        } else if let Some(cycle) = &request.cycle_id {
            Scope::Cycle(cycle).identifier()?
        } else {
            Scope::Root(&context.host.identity().backend_id).identifier()?
        };
        let (saved, cut) = crate::host::views::read(context, owner, &key, request.at.as_ref(), async {
            let store = context.host.store();
            let pending = if request.pending_only { context.host.pending()? } else { Vec::new() };
            // Pending Prompts Live Only in Executions Awaiting an Answer; Other Lists Read Their Cycle or Every Execution.
            let selected = match (&request.execution_id, &request.cycle_id) {
                _ if request.pending_only => {
                    pending.iter().map(|(execution, _)| execution.clone()).collect::<BTreeSet<_>>().into_iter().collect()
                }
                (None, Some(cycle)) if request.parent.is_empty() => store.cycle_executions(cycle)?,
                _ => store.identifiers()?,
            };
            let mut prompts = Vec::new();
            for id in selected {
                if request.execution_id.as_ref().is_some_and(|selected| selected != &id)
                    || !request.parent.is_empty() && request.parent != id
                {
                    continue;
                }
                let snapshot = crate::host::execution_state::evidence_of(context, &id, &catalog::KINDS)?;
                if request.cycle_id.as_ref().is_some_and(|selected| selected != &snapshot.execution.cycle) {
                    continue;
                }
                for entry in snapshot.evidence.iter().filter(|entry| entry.kind == "prompt") {
                    let question = PromptsCreateRequest::decode(entry.payload.as_slice())?;
                    let waiting = pending.iter().any(|(execution, pending)| execution == &id && pending.prompt == question.prompt);
                    let name = crate::host::projection::prompt_id(&id, &question.prompt, entry.position);
                    let view = catalog::project(&snapshot, entry, question, &name)?;
                    if !request.pending_only || view.response.is_none() && waiting {
                        prompts.push(view);
                    }
                }
            }
            Ok(PromptsListResponse { prompts, ..Default::default() })
        })
        .await?;
        let (prompts, next_page_token) = if request.pending_only {
            (saved.prompts, String::new())
        } else {
            crate::host::views::page(
                saved.prompts,
                &cut,
                request.page.as_ref(),
                context.settings.page_items,
                context.settings.message_bytes,
            )?
        };
        crate::host::bounded_reply(
            context,
            PromptsListResponse {
                prompts,
                resolved_at: Some(cut),
                next_page_token,
            },
        )
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(PromptsListRequest, PromptsListResponse, context, "dokime.host.v1", "Prompts", "List");
