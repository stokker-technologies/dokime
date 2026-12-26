/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Secrets Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::SecretsGetRequest;
use dokime_protocol::host::SecretsGetResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Secrets/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// A Plugin Reads Only the Secrets It Declares, Inside or Outside an Execution; Clients Read Any.
pub async fn handle(context: &Context, plugin: Option<&str>, request: SecretsGetRequest) -> Result<SecretsGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        if let Some(plugin) = plugin {
            let (secret, generation) = declared(context, plugin, &request.name, ID).await?;
            let cut = crate::host::secrets::list::cut(context, &request.name, generation, request.at.as_ref())?;
            return Ok(SecretsGetResponse {
                secret: secret.into_bytes(),
                value: None,
                revision: Vec::new(),
                resolved_at: Some(cut),
            });
        }
        let crate::host::secrets::store::Reply::Lookup(value, generation) =
            crate::host::secrets::store::perform(context, crate::host::secrets::store::Action::Lookup(request.name.clone())).await?
        else {
            return Err(Error::Invalid("Get Secret: Restart the Secret Store".into()));
        };
        let cut = crate::host::secrets::list::cut(context, &request.name, generation, request.at.as_ref())?;
        let secret =
            value.value.as_ref().ok_or_else(|| Error::Invalid("Get Secret: Restore Its Protected Value".into()))?.as_bytes().to_vec();
        Ok(SecretsGetResponse {
            secret,
            value: Some(value),
            revision: generation.to_be_bytes().to_vec(),
            resolved_at: Some(cut),
        })
    })
    .await
}

/// A Plugin's Declared Secret and Its Generation: the Host-Wide Value Stored Under Exactly That Identifier.
pub(crate) async fn declared(context: &Context, plugin: &str, name: &str, action: &str) -> Result<(String, u64)> {
    crate::host::plugins::secrets::require_declared(context, plugin, name, action).await?;
    let missing = || Error::NotFound(format!("{action}: Add the Secret {name:?} in Secret Storage"));
    if !crate::host::secrets::store::availability(&context.host.store(), name)? {
        return Err(missing());
    }
    let crate::host::secrets::store::Reply::Lookup(value, generation) =
        crate::host::secrets::store::perform(context, crate::host::secrets::store::Action::Lookup(name.into())).await?
    else {
        return Err(Error::Unavailable(format!("{action}: Read Its Protected Revision")));
    };
    Ok((value.value.ok_or_else(missing)?, generation))
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SecretsGetRequest, SecretsGetResponse, caller, "dokime.host.v1", "Secrets", "Get");
