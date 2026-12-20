/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Files Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_operations::storage::{GetFileBytes, GetFileBytesRequest};
use harmos_protocol::model::{FileReference, ReadCut};
use harmos_runtime::storage;

// Local Imports
use crate::host::Context;
use crate::host::files::transfer;
use crate::{Error, Result};
use dokime_protocol::host::{FilesGetRequest, FilesGetResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Files/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: FilesGetRequest) -> Result<FilesGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        let file = request.file.ok_or_else(|| Error::Invalid(format!("{ID}: Supply Its Reference")))?;
        transfer::authorize(context, &file, true)?;
        let resolved_at = verify(context, &file, request.at).await?;
        crate::host::bounded_reply(
            context,
            FilesGetResponse {
                file: Some(file),
                chunk_bytes: transfer::chunk_bytes(context).await? as u64,
                message_bytes: context.settings.message_bytes as u64,
                resolved_at,
            },
        )
    })
    .await
}

/// Harmos Checks the Complete Immutable Publication Even for a Read at EOF.
pub(crate) async fn verify(context: &Context, file: &FileReference, at: Option<ReadCut>) -> Result<Option<ReadCut>> {
    let selected = storage::FileReference::try_from(file.clone()).map_err(|cause| Error::Invalid(format!("{ID}: {cause}")))?;
    let response = context
        .storage::<GetFileBytes>(GetFileBytesRequest {
            file: Some(selected),
            offset: file.length,
            max_bytes: 1,
            at,
        })
        .await?;
    Ok(response.resolved_at)
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(FilesGetRequest, FilesGetResponse, context, "dokime.host.v1", "Files", "Get");
