/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Content Artifacts List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use crate::{Result, host::Context};
use dokime_protocol::host::content::ArtifactsListRequest;
use dokime_protocol::host::content::ArtifactsListResponse;
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope};
use dokime_storage::persisted::Scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.content.Artifacts/List";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Artifacts of a Scope as They Are Now, Without Retaining a View; Internal Readers Like Report Capture Use It.
pub(crate) async fn current(context: &Context, scope: Option<&ArtifactScope>) -> Result<Vec<ArtifactMetadata>> {
    // A Scoped List Reads Only Its Cycle's or Execution's Artifacts Through Their Scope Markers.
    let execution = scope.and_then(|scope| scope.execution_id.as_deref());
    let cycle = match scope.and_then(|scope| scope.cycle_id.clone()) {
        Some(cycle) => Some(cycle),
        None => execution.map(|execution| context.host.store().metadata(execution)).transpose()?.map(|metadata| metadata.execution.cycle),
    };
    let mut cases = std::collections::BTreeSet::new();
    if let (Some(case), Some(cycle)) = (scope.and_then(|scope| scope.case_id.as_ref()), cycle.as_ref()) {
        for row in context.host.store().cycle_rows(cycle)? {
            if row.case_id == *case {
                cases.insert(row.snapshot.execution.identifier);
            }
        }
    }
    Ok(crate::host::content::scoped_records(context, cycle.as_deref(), execution)
        .await?
        .into_iter()
        .filter_map(|stored| stored.artifact)
        .filter(|artifact| {
            scope.is_none_or(|selected| {
                artifact.scope.as_ref().is_some_and(|scope| {
                    selected.cycle_id.as_ref().is_none_or(|id| scope.cycle_id.as_ref() == Some(id))
                        && selected.execution_id.as_ref().is_none_or(|id| scope.execution_id.as_ref() == Some(id))
                        && selected.case_id.as_ref().is_none_or(|id| {
                            scope.case_id.as_ref() == Some(id)
                                || scope.execution_id.as_ref().is_some_and(|execution| cases.contains(execution))
                        })
                })
            })
        })
        .collect())
}

pub async fn handle(context: &Context, request: ArtifactsListRequest) -> Result<ArtifactsListResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        crate::host::views::continuation(request.page.as_ref(), request.at.as_ref())?;
        let key = format!("artifacts/{}", crate::host::views::hex(&request.scope.as_ref().map(Message::encode_to_vec).unwrap_or_default()));
        let owner = if let Some(execution) = request.scope.as_ref().and_then(|scope| scope.execution_id.as_deref()) {
            Scope::Execution(execution).identifier()?
        } else if let Some(cycle) = request.scope.as_ref().and_then(|scope| scope.cycle_id.as_deref()) {
            Scope::Cycle(cycle).identifier()?
        } else {
            Scope::Root(&context.host.identity().backend_id).identifier()?
        };
        let (saved, cut) = crate::host::views::read(context, owner, &key, request.at.as_ref(), async {
            Ok(ArtifactsListResponse {
                artifacts: current(context, request.scope.as_ref()).await?,
                ..Default::default()
            })
        })
        .await?;
        let (mut artifacts, next_page_token) = crate::host::views::page(
            saved.artifacts,
            &cut,
            request.page.as_ref(),
            context.settings.page_items,
            context.settings.message_bytes,
        )?;
        crate::host::content::growing::overlay(context, &mut artifacts).await?;
        crate::host::bounded_reply(
            context,
            ArtifactsListResponse {
                artifacts,
                resolved_at: Some(cut),
                next_page_token,
            },
        )
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(ArtifactsListRequest, ArtifactsListResponse, context, "dokime.host.v1.content", "Artifacts", "List");
