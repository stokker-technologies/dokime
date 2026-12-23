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

/// What a Message Calls a Plugin: Its Declared Label, Never Its Raw Identifier.
pub fn plugin_label(entry: &harmos_protocol::host::PluginEntry) -> String {
    let declarations = entry.description.as_ref().and_then(|description| description.declarations.as_ref());
    match declarations.and_then(plugin_metadata) {
        Some(metadata) if !metadata.label.is_empty() => format!("Plugin {}", metadata.label),
        _ => "Its Plugin".into(),
    }
}

/// The Streams a Plugin's Steps Write; No Producer Declares Them, So Their Contracts Carry Their Label and Row.
pub fn written_streams(
    declarations: &harmos_protocol::model::Declarations,
) -> Result<Vec<harmos_protocol::model::StreamDeclaration>, prost::DecodeError> {
    let mut written = Vec::new();
    for section in declarations.sections.iter().filter(|section| section.r#type == "dokime.model.v1.StreamContracts") {
        let contracts = super::StreamContracts::decode(section.payload.as_slice())?;
        written.extend(contracts.streams.into_iter().filter(|stream| !stream.row.is_empty()).map(|stream| {
            harmos_protocol::model::StreamDeclaration {
                id: stream.identifier,
                row: stream.row,
                description: stream.label,
                ..Default::default()
            }
        }));
    }
    Ok(written)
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
