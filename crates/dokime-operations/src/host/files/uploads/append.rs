/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Files Uploads Append

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_operations::storage::{AppendFileBytes, AppendFileBytesRequest};

// Local Imports
use crate::host::Context;
use crate::host::files::transfer;
use crate::{Error, Result};
use dokime_protocol::host::files::{UploadsAppendRequest, UploadsAppendResponse};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.files.Uploads/Append";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: UploadsAppendRequest) -> Result<UploadsAppendResponse> {
    transfer::require_open_upload(context, request.upload.as_ref())?;
    derived(context, request).await
}

pub(crate) async fn derived(context: &Context, request: UploadsAppendRequest) -> Result<UploadsAppendResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        super::authorize(context, request.upload.as_ref())?;
        let (maximum, mutation) = transfer::admission(context, ID, &request.request_id).await?;
        if request.data.len() > maximum {
            return Err(Error::Bound(format!("{ID}: Respect the Returned Chunk Bound")));
        }
        let session = transfer::session(request.upload)?;
        let native = AppendFileBytesRequest {
            session: Some(session),
            offset: request.offset,
            data: request.data,
            mutation: None,
        };
        let response = transfer::write(context, ID, &request.request_id, mutation, |mutation| {
            context.storage::<AppendFileBytes>(AppendFileBytesRequest {
                mutation: Some(mutation),
                ..native.clone()
            })
        })
        .await?;
        Ok(UploadsAppendResponse {
            upload: response.production.map(transfer::upload),
            receipt: response.receipt,
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(UploadsAppendRequest, UploadsAppendResponse, context, "dokime.host.v1.files", "Uploads", "Append");
