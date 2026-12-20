/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Metadata

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use crate::model::{Metadata, PromptAction};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Metadata {
    pub fn new(identifier: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        }
    }
}

impl PromptAction {
    pub fn new(identifier: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

/// Read the plugin's metadata contribution, if present and decodable.
pub fn plugin_metadata(declarations: &harmos_protocol::model::Declarations) -> Option<Metadata> {
    let section = declarations.sections.iter().find(|section| section.r#type == "dokime.model.v1.Metadata")?;
    Metadata::decode(section.payload.as_slice()).ok()
}

pub(crate) fn from_label(label: String) -> Metadata {
    let mut identifier = String::new();
    for word in label.split(|character: char| !character.is_alphanumeric()).filter(|word| !word.is_empty()) {
        if !identifier.is_empty() {
            identifier.push('.');
        }
        identifier.push_str(&word.to_lowercase());
    }
    Metadata {
        identifier,
        label,
        description: String::new(),
        ..Default::default()
    }
}

/* === Private Functions === */

/* === Tests === */
