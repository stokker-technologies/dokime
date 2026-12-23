/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Native Product Objects

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_domain::{Error, Identified, Identifier, Result};
use harmos_storage::{ObjectCatalog, ObjectDefinition, ObjectRetention, StoredObject};

// Local Imports
use super::bindings::Protobuf;

/* === Constants === */

/* === Macros === */

macro_rules! object {
    ($type:ident, $id:literal, [$($owner:literal),+]) => {
        object!($type, $id, [$($owner),+], false);
    };
    ($type:ident, $id:literal, [$($owner:literal),+], $exact:literal) => {
        impl Identified for $type {
            const ID: &'static str = $id;
        }
        impl StoredObject for $type {
            type Key = str;
            const RETENTION: ObjectRetention = ObjectRetention::All;
            fn key(&self) -> &str {
                &self.key
            }
            fn scope(&self) -> Option<&Identifier> {
                Some(&self.scope)
            }
            fn validate(&self) -> Result<()> {
                let allowed = [$($owner),+];
                let valid = self.scope.as_str().split_once('/').is_some_and(|(kind, key)| !key.is_empty() && allowed.contains(&kind));
                let exact = !$exact || self.scope.as_str() == format!("{}/{}", allowed[0], self.key);
                if !valid || !exact {
                    return Err(Error::InvalidInput { field: "product object scope", reason: "select the object's exact durable owner" });
                }
                Ok(())
            }
        }
    };
}

/* === Type Aliases === */

/* === Structs === */

#[derive(harmos_domain::Message, Clone, Debug, PartialEq)]
pub struct Cycle {
    pub key: String,
    pub scope: Identifier,
    pub metadata: Protobuf,
    pub sealed: bool,
    pub paused: bool,
    pub archived: bool,
    pub continue_automatically: bool,
    pub created_ns: Option<i64>,
    pub started_ns: Option<i64>,
    pub updated_ns: Option<i64>,
    pub rerun_of: Option<String>,
}

impl Cycle {
    /// An Open, Active Cycle With Only Its Owner and Metadata.
    pub fn open(key: String, scope: Identifier, metadata: Protobuf) -> Self {
        Self {
            key,
            scope,
            metadata,
            sealed: false,
            paused: false,
            archived: false,
            continue_automatically: false,
            created_ns: None,
            started_ns: None,
            updated_ns: None,
            rerun_of: None,
        }
    }
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

object!(Cycle, "dokime.cycle", ["cycle"], true);

/* === Public Functions === */

pub fn catalog() -> ObjectCatalog {
    ObjectCatalog {
        entries: vec![ObjectDefinition::of::<Cycle>()],
    }
}

/* === Private Functions === */

/* === Tests === */
