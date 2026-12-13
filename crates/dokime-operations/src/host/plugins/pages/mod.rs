/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Settings Pages

/* === Modules === */

pub mod act;
pub mod get;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::host::PluginState;
use prost::Message;

// Local Imports
use crate::host::Context;
use crate::{Error, Result};
use dokime_protocol::model::PluginPage;

/* === Constants === */

/// The Catalog Section a Plugin Declares Its Settings Page In.
pub const SECTION: &str = "dokime.model.v1.PluginPage";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Plugin's Declared Page and Whether the Plugin Can Answer Calls Now.
pub(crate) struct Declared {
    pub page: Option<PluginPage>,
    pub ready: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Page Plugin `name` Declares, If Any.
pub(crate) async fn declared(context: &Context, name: &str, action: &str) -> Result<Declared> {
    let plugins = context.host.plugins().await?;
    let entry =
        plugins.iter().find(|entry| entry.name == name).ok_or_else(|| Error::NotFound(format!("{action}: Install the Plugin First")))?;
    let section = entry
        .description
        .as_ref()
        .and_then(|description| description.declarations.as_ref())
        .and_then(|catalog| catalog.sections.iter().find(|section| section.r#type == SECTION));
    Ok(Declared {
        page: section.map(|section| PluginPage::decode(section.payload.as_slice())).transpose()?,
        ready: entry.state == PluginState::Ready as i32,
    })
}

/// Call One of a Plugin's Page Operations.
pub(crate) async fn call<Q: Message, R: Message + Default>(
    context: &Context, operation: &str, request: Q, action: &'static str,
) -> Result<R> {
    let payload =
        context.operations.call_encoded(operation, request.encode_to_vec()).await.map_err(|source| Error::Native { action, source })?;
    Ok(R::decode(payload.as_slice())?)
}

/* === Private Functions === */

/* === Tests === */
