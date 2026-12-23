/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Frozen Execution Stream Owners

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;

// Third Party Imports
use harmos_protocol::host::{PluginEntry, PluginState};
use harmos_protocol::model::Declarations;
use harmos_protocol::schema::{merge_message_types, message_types};

// Local Imports
use crate::{Error, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct Streams {
    pub catalog: Declarations,
    pub owners: BTreeMap<String, Vec<String>>,
    /// The Streams This Template's Own Steps Write, Which No Plugin Is Asked to Sample.
    pub written: Vec<String>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Resolve Through the Installed Plugin Inventory and Freeze the Selected Row Types.
pub fn resolve(plugin: &PluginEntry, plugins: &[PluginEntry], streams: &[String]) -> Result<Streams> {
    let mut catalog = plugin
        .description
        .as_ref()
        .and_then(|description| description.declarations.clone())
        .ok_or_else(|| Error::Precondition("Capture Execution Streams: Discover the Template Plugin Catalog".into()))?;
    let mut owners = BTreeMap::<String, Vec<String>>::new();
    let declared = dokime_protocol::model::written_streams(&catalog)?;
    let mut written = Vec::new();
    for stream in streams {
        if let Some(declaration) = declared.iter().find(|declaration| declaration.id == *stream) {
            if !written.contains(stream) {
                written.push(stream.clone());
                catalog.streams.push(declaration.clone());
            }
            continue;
        }
        let declares = |plugin: &&PluginEntry| {
            plugin
                .description
                .as_ref()
                .and_then(|description| description.declarations.as_ref())
                .is_some_and(|catalog| catalog.streams.iter().any(|declaration| declaration.id == *stream))
        };
        let mut declaring = plugins.iter().filter(declares).filter(|plugin| plugin.state == PluginState::Ready as i32);
        let owner = declaring.next().ok_or_else(|| unready(stream, plugins.iter().find(declares)))?;
        if declaring.next().is_some() {
            return Err(Error::Precondition(format!(
                "Capture Execution Stream {stream}: Remove the Duplicate Stream Declaration From the Installed Plugins"
            )));
        }
        let selected = owners.entry(owner.name.clone()).or_default();
        if selected.contains(stream) {
            continue;
        }
        selected.push(stream.clone());
        if owner.name == plugin.name {
            continue;
        }
        let peer = owner.description.as_ref().unwrap().declarations.as_ref().unwrap();
        let declaration = peer.streams.iter().find(|declaration| declaration.id == *stream).unwrap();
        let types = peer
            .types
            .as_ref()
            .ok_or_else(|| Error::Precondition(format!("Freeze Execution Stream {stream}: Rebuild Its Plugin With Row Descriptors")))?;
        let rows = message_types(types, &declaration.row).map_err(|source| {
            Error::Precondition(format!("Freeze Execution Stream {stream}: Rebuild Its Plugin With Valid Row Descriptors: {source}"))
        })?;
        merge_message_types(catalog.types.get_or_insert_default(), rows).map_err(|source| {
            Error::Precondition(format!("Freeze Execution Stream {stream}: Rebuild the Plugins With Matching Row Descriptors: {source}"))
        })?;
        catalog.streams.push(declaration.clone());
    }
    Ok(Streams { catalog, owners, written })
}

/* === Private Functions === */

/// Name the Declaring Plugin That Is Not Ready and Why, or Ask for One When None Declares the Stream.
fn unready(stream: &str, declaring: Option<&PluginEntry>) -> Error {
    let Some(plugin) = declaring else {
        return Error::Precondition(format!("Capture Execution Stream {stream}: Install or Enable the Plugin That Declares It"));
    };
    let label = dokime_protocol::model::plugin_label(plugin);
    let state = match PluginState::try_from(plugin.state) {
        Ok(PluginState::Connecting) => "Is Starting",
        Ok(PluginState::Offline) => "Is Reconnecting",
        Ok(PluginState::Stopping | PluginState::Stopped) => "Is Stopped",
        _ => "Failed",
    };
    let cause = plugin.failure.as_ref().map(|failure| format!(" ({})", failure.message)).unwrap_or_default();
    Error::Precondition(format!("Capture Execution Stream {stream}: {label} {state}{cause}; Start the Run Once It Is Ready"))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use harmos_protocol::host::PluginDescription;
    use harmos_protocol::model::{Failure, StreamDeclaration};

    use super::*;

    fn declaring(state: PluginState, failure: Option<&str>) -> PluginEntry {
        let declarations = Declarations {
            streams: vec![StreamDeclaration {
                id: "host.wifi_rssi".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        PluginEntry {
            name: "host".into(),
            state: state as i32,
            failure: failure.map(|message| Failure {
                message: message.into(),
                ..Default::default()
            }),
            description: Some(PluginDescription {
                id: "host".into(),
                declarations: Some(declarations),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn a_stream_whose_plugin_failed_names_the_plugin_and_its_failure() {
        let template = declaring(PluginState::Ready, None);
        let plugins = [declaring(PluginState::Unavailable, Some("plugin connection closed"))];
        let Err(error) = resolve(&template, &plugins, &["host.wifi_rssi".into()]) else { panic!("Refuse an Unready Owner") };
        assert_eq!(
            error.to_string(),
            "Capture Execution Stream host.wifi_rssi: Its Plugin Failed (plugin connection closed); Start the Run Once It Is Ready"
        );
        let Err(error) = resolve(&template, &[], &["host.wifi_rssi".into()]) else { panic!("Refuse an Undeclared Stream") };
        assert!(error.to_string().ends_with("Install or Enable the Plugin That Declares It"));
    }
}
