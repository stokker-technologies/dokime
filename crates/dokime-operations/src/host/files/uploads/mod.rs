/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Uploads

/* === Modules === */

pub mod append;
pub mod create;
pub mod delete;
pub mod get;
pub mod publish;
pub mod resume;

/* === Imports === */

// Standard Library Imports
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

// Third Party Imports
use harmos_protocol::model::Upload;

// Local Imports
use crate::host::Context;
use crate::{Error, Result};

/* === Structs === */

/// The Uploads Each Running Execution's Plugin Opened. Storage Keeps No Owner for an Unpublished File, So a Plugin
/// Reaches an Upload Only When It Opened It in Its Own Execution, However It Learned the Upload's ID.
#[derive(Default)]
pub struct Owners(Mutex<HashMap<String, HashSet<String>>>);

/* === Implementations === */

impl Owners {
    pub(crate) fn record(&self, execution: &str, upload: &str) {
        if let Ok(mut owned) = self.0.lock() {
            owned.entry(execution.to_owned()).or_default().insert(upload.to_owned());
        }
    }
    /// Forgets an Ending Execution's Uploads; Its Evidence Accepts No More Content.
    pub fn discard(&self, execution: &str) {
        if let Ok(mut owned) = self.0.lock() {
            owned.remove(execution);
        }
    }
    fn owns(&self, execution: &str, upload: &str) -> bool {
        self.0.lock().is_ok_and(|owned| owned.get(execution).is_some_and(|uploads| uploads.contains(upload)))
    }
}

/* === Public Functions === */

/// Clients Reach Every Upload; a Plugin Only Those Its Own Execution Opened.
pub(crate) fn authorize(context: &Context, upload: Option<&Upload>) -> Result<()> {
    if let (Some(caller), Some(upload)) = (&context.caller, upload)
        && !context.uploads.owns(&caller.execution, &upload.id)
    {
        return Err(Error::Permission("Access Upload: Select an Upload the Calling Execution Opened".into()));
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::Owners;

    #[test]
    fn plugins_reach_only_their_own_executions_uploads() {
        let owners = Owners::default();
        owners.record("first", "upload");
        assert!(owners.owns("first", "upload"));
        assert!(!owners.owns("second", "upload"));
        assert!(!owners.owns("first", "other"));
        owners.discard("first");
        assert!(!owners.owns("first", "upload"));
    }
}
