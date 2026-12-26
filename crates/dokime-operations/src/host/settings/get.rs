/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Settings Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Result, host::Context};
use dokime_protocol::host::SettingsGetRequest;
use dokime_protocol::host::SettingsGetResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Settings/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, _request: SettingsGetRequest) -> Result<SettingsGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async { crate::host::settings::preferences::read(context) }).await
}

crate::native::unary!(SettingsGetRequest, SettingsGetResponse, context, "dokime.host.v1", "Settings", "Get");
