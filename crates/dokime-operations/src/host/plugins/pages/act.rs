/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Run an Action on a Plugin's Settings Page

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::{call, declared};
use crate::host::plugins::secrets::selected;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::plugins::{PagesActRequest, PagesActResponse};
use dokime_protocol::model::{PluginActionReply, PluginActionRequest};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.plugins.Pages/Act";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: PagesActRequest) -> Result<PagesActResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let name = selected(Some(&request.name), ID)?;
        let declared = declared(context, name, ID).await?;
        // Only an Action the Plugin Put on Its Own Page Runs; the Request Never Names an Operation.
        let operation = declared
            .page
            .iter()
            .flat_map(|page| &page.sections)
            .flat_map(|section| &section.actions)
            .find(|action| action.metadata.as_ref().is_some_and(|metadata| metadata.identifier == request.action))
            .map(|action| action.operation.clone())
            .ok_or_else(|| Error::NotFound(format!("{ID}: Choose an Action on the Plugin's Page")))?;
        if !declared.ready {
            return Err(Error::Precondition(format!("{ID}: Wait for the Plugin to Start")));
        }
        let reply = call::<_, PluginActionReply>(context, &operation, PluginActionRequest {}, "Run Plugin Action").await?;
        Ok(PagesActResponse { reply: Some(reply) })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(PagesActRequest, PagesActResponse, context, "dokime.host.v1.plugins", "Pages", "Act");
