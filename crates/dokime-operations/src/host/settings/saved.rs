/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host Settings Saved in the Root's settings.toml

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::Receipt;
use prost_reflect::ReflectMessage;

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_storage::settings::Reflected;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// The Saved Setting, Else Its Default, and Its Revision (Empty When Nothing Is Saved).
pub fn read<T: ReflectMessage + Default>(context: &Context, key: &str) -> Result<(T, Vec<u8>)> {
    let (value, revision) = context.host.store().host_settings().revised::<Reflected<T>>(key)?;
    Ok((value.map(|value| value.0).unwrap_or_default(), revision))
}

/// Save the Whole Setting at Its Expected Revision; Repeating an Applied Save Answers as Applied.
pub fn replace<T: ReflectMessage + Default + PartialEq + Clone>(
    context: &Context, key: &str, expected: &[u8], value: T, request_id: &str,
) -> Result<(T, Vec<u8>, Receipt)> {
    let receipt = Receipt {
        request_id: request_id.into(),
        completed: true,
        ..Default::default()
    };
    let store = context.host.store();
    let settings = store.host_settings();
    if let Some(revision) = settings.replace(key, expected, &Reflected(value.clone()))? {
        return Ok((value, revision, receipt));
    }
    let (current, revision) = read::<T>(context, key)?;
    if current == value {
        return Ok((current, revision, receipt));
    }
    Err(Error::Conflict(format!("Set {key}: Refresh Its Revision Before Saving")))
}

/* === Private Functions === */

/* === Tests === */
