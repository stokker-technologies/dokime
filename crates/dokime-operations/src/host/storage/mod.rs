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

pub mod administration;
pub mod sources;

/* === Imports === */

// Third Party Imports
use harmos_operations::storage::{CompoundOutcome, DeleteScope, DeleteScopeRequest};
use harmos_protocol::model::Receipt;

// Local Imports
use crate::host::{Context, files::transfer};
use crate::{Error, Result};
use dokime_storage::persisted::Scope;

/* === Public Functions === */

/// Delete Every Native Object, Record, Sample and File One Owner Holds, Idempotently Under Its Request.
pub(crate) async fn delete_scope(context: &Context, owner: Scope<'_>, title: &str, request_id: &str) -> Result<Receipt> {
    let scope = owner.identifier()?;
    let action = format!("{scope}/delete");
    let mut request = DeleteScopeRequest {
        mutation: Some(transfer::mutation(context, &action, request_id).await?),
        scope,
    };
    let deleted = async {
        match context.storage::<DeleteScope>(request.clone()).await {
            Err(source) if transfer::expired(&source) => {
                request.mutation = Some(transfer::mutation(context, &action, request_id).await?);
                context.storage::<DeleteScope>(request).await
            }
            response => response,
        }
    }
    .await;
    // Even a Deletion Reported Failed May Have Removed Listed Artifacts.
    context.artifacts.forget().await;
    let response = deleted?;
    if matches!(response.outcome, CompoundOutcome::Conflict { .. }) {
        return Err(Error::Conflict(format!("{title}: Refresh It Before Deleting It")));
    }
    let mut receipt = response.receipt.ok_or_else(|| Error::Precondition(format!("{title}: Return Its Durable Receipt")))?;
    receipt.request_id = request_id.into();
    Ok(receipt)
}
