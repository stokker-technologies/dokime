/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Secrets Delete

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::SecretsDeleteRequest;
use dokime_protocol::host::SecretsDeleteResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Secrets/Delete";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// A Plugin Deletes Only the Secrets It Declares, Inside or Outside an Execution; Clients Delete Any.
pub async fn handle(context: &Context, plugin: Option<&str>, request: SecretsDeleteRequest) -> Result<SecretsDeleteResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let mut request = request;
        if let Some(plugin) = plugin {
            for name in &request.names {
                crate::host::plugins::secrets::require_declared(context, plugin, name, ID).await?;
            }
            request.expected_revision = crate::host::secrets::store::generation(&context.host.store())?;
        }
        let receipt = crate::host::views::receipt(context, &request.request_id)?;
        let crate::host::secrets::store::Reply::Snapshot(snapshot) =
            crate::host::secrets::store::perform(context, crate::host::secrets::store::Action::Remove(request.clone())).await?
        else {
            return Err(Error::Invalid("Delete Secret: Restart the Secret Store".into()));
        };
        context.host.signal_change();
        Ok(SecretsDeleteResponse {
            receipt: Some(receipt),
            cleanup_pending: snapshot.cleanup_pending,
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SecretsDeleteRequest, SecretsDeleteResponse, caller, "dokime.host.v1", "Secrets", "Delete");
