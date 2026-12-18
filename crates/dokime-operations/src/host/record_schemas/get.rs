/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Catalog Record Schemas Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::RecordSchemasGetRequest;
use dokime_protocol::host::RecordSchemasGetResponse;
use dokime_protocol::host::RecordSchemasListRequest;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.RecordSchemas/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Select the Record Schema From the Live Catalog, or From the Catalog the Parent Execution Froze.
pub async fn handle(context: &Context, request: RecordSchemasGetRequest) -> Result<RecordSchemasGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        let reply =
            crate::host::record_schemas::list::handle(context, RecordSchemasListRequest { parent: request.parent, at: request.at }).await?;
        let value = reply
            .values
            .into_iter()
            .find(|value| value.record_type == request.name)
            .ok_or_else(|| Error::NotFound("Get RecordSchemas: Select a Declared Record Type".into()))?;
        Ok(RecordSchemasGetResponse {
            value: Some(value),
            resolved_at: reply.resolved_at,
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(RecordSchemasGetRequest, RecordSchemasGetResponse, context, "dokime.host.v1", "RecordSchemas", "Get");
