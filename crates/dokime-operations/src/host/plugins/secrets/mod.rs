/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Secret Requirements

/* === Modules === */

pub mod list;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;

// Third Party Imports
use harmos_protocol::host::{PluginEntry, PluginState};
use prost::Message;
use zeroize::Zeroizing;

// Local Imports
use crate::host::Context;
use crate::host::secrets::store::Action;
use crate::{Error, Result};
use dokime_protocol::host::plugins::SecretRequirement;
use dokime_protocol::model::{Metadata, SecretDeclaration, SecretsDeclarations};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Refuses an Identifier the Calling Plugin Did Not Declare; a Declared One Names Its Host-Wide Secret Directly.
pub async fn require_declared(context: &Context, plugin: &str, identifier: &str, action: &str) -> Result<()> {
    let refused = || Error::Permission(format!("{action}: Declare the Secret {identifier:?} in the Calling Plugin"));
    let plugins = context.host.plugins().await?;
    let plugin = plugins.iter().find(|entry| entry.name == plugin).ok_or_else(refused)?;
    let declared = declarations(plugin)?
        .iter()
        .any(|declaration| declaration.metadata.as_ref().is_some_and(|metadata| metadata.identifier == identifier));
    if !declared {
        return Err(refused());
    }
    Ok(())
}
pub(crate) fn declarations(plugin: &PluginEntry) -> Result<Vec<SecretDeclaration>> {
    let mut declarations = BTreeMap::new();
    let sections = plugin
        .description
        .as_ref()
        .and_then(|description| description.declarations.as_ref())
        .map(|catalog| catalog.sections.as_slice())
        .unwrap_or_default();
    for section in sections {
        if section.r#type != "dokime.model.v1.SecretsDeclarations" {
            continue;
        }
        for declaration in SecretsDeclarations::decode(section.payload.as_slice())?.secrets {
            let identifier = declaration
                .metadata
                .as_ref()
                .map(|metadata| metadata.identifier.as_str())
                .filter(|identifier| !identifier.is_empty())
                .ok_or_else(|| Error::Invalid("Read Secret Declarations: Supply a Declared Name".into()))?;
            if declarations.insert(identifier.to_owned(), declaration).is_some() {
                return Err(Error::Invalid("Read Secret Declarations: Declare Each Name Once".into()));
            }
        }
    }
    Ok(declarations.into_values().collect())
}
/// Stores Each Ready Plugin's Declared Default Under Its Identifier While Secret Storage Lacks It; a Stored Secret Is Never Replaced.
pub async fn seed_defaults(context: &Context, plugins: &[PluginEntry]) -> Result<()> {
    let store = context.host.store();
    let mut defaults = BTreeMap::new();
    for plugin in plugins.iter().filter(|plugin| plugin.state == PluginState::Ready as i32) {
        for declaration in declarations(plugin)? {
            let (Some(metadata), Some(default)) = (declaration.metadata, declaration.default) else {
                continue;
            };
            if defaults.contains_key(&metadata.identifier) || crate::host::secrets::store::availability(&store, &metadata.identifier)? {
                continue;
            }
            let seeded = Metadata {
                identifier: metadata.identifier.clone(),
                label: metadata.label,
                description: metadata.description,
                ..Default::default()
            };
            defaults.insert(metadata.identifier, (seeded, Zeroizing::new(default)));
        }
    }
    if !defaults.is_empty() {
        crate::host::secrets::store::perform(context, Action::Seed(defaults.into_values().collect())).await?;
    }
    Ok(())
}
/// Each Declared Identifier and Whether Secret Storage Holds a Secret Under Exactly That Identifier.
pub(crate) async fn requirements(context: &Context, name: &str) -> Result<Vec<SecretRequirement>> {
    let plugins = context.host.plugins().await?;
    let plugin = plugins
        .iter()
        .find(|plugin| plugin.name == name)
        .ok_or_else(|| Error::NotFound("List Plugin Secrets: Select a Plugin Entry".into()))?;
    let mut requirements = Vec::new();
    for declaration in declarations(plugin)? {
        let identifier = &declaration.metadata.as_ref().unwrap().identifier;
        let available = crate::host::secrets::store::availability(&context.host.store(), identifier)?;
        // The View Never Echoes a Declared Default; Secret Storage Holds It Once Seeded.
        requirements.push(SecretRequirement {
            declaration: Some(SecretDeclaration { default: None, ..declaration }),
            available,
        });
    }
    Ok(requirements)
}
pub(crate) fn selected<'a>(name: Option<&'a str>, action: &str) -> Result<&'a str> {
    name.filter(|name| !name.is_empty()).ok_or_else(|| Error::Invalid(format!("{action}: Select a Plugin Entry")))
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::declarations;
    use dokime_protocol::model::{Metadata, SecretDeclaration, SecretsDeclarations};
    use harmos_protocol::host::{PluginDescription, PluginEntry};
    use harmos_protocol::model::{Declarations, Section};
    use prost::Message;

    fn plugin(names: &[&str]) -> PluginEntry {
        let declarations = SecretsDeclarations {
            secrets: names
                .iter()
                .map(|name| SecretDeclaration {
                    metadata: Some(Metadata {
                        identifier: (*name).into(),
                        ..Default::default()
                    }),
                    required: true,
                    default: None,
                })
                .collect(),
        };
        PluginEntry {
            name: "provider".into(),
            description: Some(PluginDescription {
                declarations: Some(Declarations {
                    sections: vec![Section {
                        r#type: "dokime.model.v1.SecretsDeclarations".into(),
                        payload: declarations.encode_to_vec(),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }
    #[test]
    fn catalog_admission_rejects_duplicate_secret_declarations() {
        assert!(declarations(&plugin(&["same", "same"])).is_err());
        assert_eq!(declarations(&plugin(&["second", "first"])).unwrap().len(), 2);
    }
}
