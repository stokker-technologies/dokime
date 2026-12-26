/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Settings Set

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};

use dokime_protocol::host::SettingsSetRequest;
use dokime_protocol::host::SettingsSetResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Settings/Set";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: SettingsSetRequest) -> Result<SettingsSetResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let value = request.value.as_ref().ok_or_else(|| Error::Invalid("Set Settings: Supply the Whole Writable Value".into()))?;
        crate::host::settings::preferences::validate(value)?;
        let (value, revision, receipt) = crate::host::settings::saved::replace(
            context,
            crate::host::settings::preferences::KEY,
            &request.expected_revision,
            value.clone(),
            &request.request_id,
        )?;
        context.host.signal_change();
        context.sync.wake();
        Ok(SettingsSetResponse {
            value: Some(value),
            revision,
            receipt: Some(receipt),
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SettingsSetRequest, SettingsSetResponse, context, "dokime.host.v1", "Settings", "Set");
