/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Secrets Set

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::SecretWritable;
use dokime_protocol::host::SecretsSetRequest;
use dokime_protocol::host::SecretsSetResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Secrets/Set";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// A Plugin Saves Only the Secrets It Declares, Inside or Outside an Execution; Clients Save Any.
pub async fn handle(context: &Context, plugin: Option<&str>, request: SecretsSetRequest) -> Result<SecretsSetResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let mut request = request;
        if let Some(plugin) = plugin {
            // A Plugin Saves Only a Value; the Entry Keeps the Label and Description It Declares.
            let metadata = crate::host::plugins::secrets::require_declared(context, plugin, &request.name, ID).await?;
            if let Some(value) = request.value.as_mut() {
                value.metadata = Some(metadata);
            }
            request.expected_revision = crate::host::secrets::store::generation(&context.host.store())?;
        }
        let receipt = crate::host::views::receipt(context, &request.request_id)?;
        let crate::host::secrets::store::Reply::Snapshot(snapshot) =
            crate::host::secrets::store::perform(context, crate::host::secrets::store::Action::Put(request.clone())).await?
        else {
            return Err(Error::Invalid("Set Secret: Restart the Secret Store".into()));
        };
        context.host.signal_change();
        Ok(SecretsSetResponse {
            value: Some(SecretWritable {
                metadata: request.value.and_then(|value| value.metadata),
                value: None,
            }),
            revision: snapshot.generation.to_be_bytes().to_vec(),
            receipt: Some(receipt),
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SecretsSetRequest, SecretsSetResponse, caller, "dokime.host.v1", "Secrets", "Set");
