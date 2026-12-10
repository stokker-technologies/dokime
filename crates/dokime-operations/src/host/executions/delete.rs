/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Executions Delete

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Result, host::Context};
use dokime_protocol::host::ExecutionsDeleteRequest;
use dokime_protocol::host::ExecutionsDeleteResponse;
use dokime_storage::persisted::Scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Executions/Delete";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: ExecutionsDeleteRequest) -> Result<ExecutionsDeleteResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let response = match context.host.store().deleted_execution(&request.request_id, &request.name)? {
            Some(response) => response,
            None => {
                let execution = crate::host::execution_state::detail(context, &request.name).await?;
                let cut = context.host.store().cut(&request.name)?;
                let response = ExecutionsDeleteResponse {
                    execution: Some(execution),
                    receipt: Some(crate::host::views::receipt(context, &request.request_id)?),
                };
                context.host.store().delete_sealed_execution(&request.request_id, &request.name, &cut.seal, &response)?;
                response
            }
        };
        // A Replay Finishes Removing the Execution's Native Content, So an Interrupted Delete Converges.
        crate::host::storage::delete_scope(context, Scope::Execution(&request.name), "Delete Execution", &request.request_id).await?;
        context.host.signal_change();
        Ok(response)
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(ExecutionsDeleteRequest, ExecutionsDeleteResponse, context, "dokime.host.v1", "Executions", "Delete");
