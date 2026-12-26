/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Read a Plugin's Settings Page

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports

// Local Imports
use super::{call, declared};
use crate::host::plugins::secrets::selected;
use crate::{Result, host::Context};
use dokime_protocol::host::plugins::{PagesGetRequest, PagesGetResponse};
use dokime_protocol::model::{PluginStatus, PluginStatusRequest};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.plugins.Pages/Get";

/// How Long One Section's Status May Take Before the Page Shows It as Unavailable.
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: PagesGetRequest) -> Result<PagesGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        let name = selected(Some(&request.name), ID)?;
        let declared = declared(context, name, ID).await?;
        let Some(page) = declared.page else {
            return Ok(PagesGetResponse::default());
        };
        let mut statuses = Vec::with_capacity(page.sections.len());
        for section in &page.sections {
            statuses.push(match (section.status.is_empty(), declared.ready) {
                (true, _) => PluginStatus::default(),
                (false, false) => PluginStatus {
                    summary: "Waiting for the plugin to start".into(),
                    attention: false,
                },
                (false, true) => status(context, &section.status).await,
            });
        }
        Ok(PagesGetResponse { page: Some(page), statuses })
    })
    .await
}

/* === Private Functions === */

/// A Section's Status Line; a Failing or Slow Plugin Shows an Unavailable Line Rather Than Failing the Page.
async fn status(context: &Context, operation: &str) -> PluginStatus {
    match tokio::time::timeout(STATUS_TIMEOUT, call::<_, PluginStatus>(context, operation, PluginStatusRequest {}, "Read Plugin Status"))
        .await
    {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            tracing::warn!(%error, operation, "plugin status failed");
            PluginStatus {
                summary: "Status unavailable".into(),
                attention: true,
            }
        }
        Err(_) => PluginStatus {
            summary: "Status unavailable".into(),
            attention: true,
        },
    }
}

/* === Tests === */

crate::native::unary!(PagesGetRequest, PagesGetResponse, context, "dokime.host.v1.plugins", "Pages", "Get");
