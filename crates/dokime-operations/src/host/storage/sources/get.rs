/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Storage Sources Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Result, host::Context};
use dokime_protocol::host::storage::SourcesGetRequest;
use dokime_protocol::host::storage::SourcesGetResponse;
use dokime_protocol::host::storage::StorageSources;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.storage.Sources/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: SourcesGetRequest) -> Result<SourcesGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        // Settings Keep No History, So a Read at a Cut Returns the Current Sources.
        let _ = request.at;
        let (value, revision) = crate::host::settings::saved::read::<StorageSources>(context, super::KEY)?;
        Ok(SourcesGetResponse {
            value: Some(value),
            revision,
            resolved_at: None,
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SourcesGetRequest, SourcesGetResponse, context, "dokime.host.v1.storage", "Sources", "Get");
