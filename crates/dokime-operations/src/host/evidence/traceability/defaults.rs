/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Default Traceability: What Every Execution Records About the Application, Its Operator and Each Contributing Plugin

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::sync::Mutex;

// Third Party Imports
use harmos_protocol::host::{PluginEntry, PluginState};
use prost::Message;
use tokio::sync::OnceCell;

// Local Imports
use crate::Resources;
use dokime_protocol::model::{Metadata, TraceabilityContribution, TraceabilityEntry, Value, value};
use dokime_protocol::plugin::{TraceabilityReadRequest, TraceabilityReadResponse};

/* === Constants === */

/// The Catalog Section a Plugin Declares Its Default Traceability In.
pub const SECTION: &str = "dokime.model.v1.TraceabilityContribution";

/// The Source Recorded on the Application's Own Entries.
const SOURCE: &str = "dokime";

/* === Macros === */

/* === Type Aliases === */

/// Each Ready Plugin's Entries, by Plugin Name and Process Start.
type PluginEntries = HashMap<(String, Option<prost_types::Timestamp>), Vec<TraceabilityEntry>>;

/* === Structs === */

/// Facts Read Once per Host and per Plugin Start, Then Written Into Every Execution.
pub struct Defaults {
    /// Reads One Key of the User's Global Git Configuration; the Host Owns How Child Processes Start.
    git_config: fn(&str) -> Option<String>,
    git: OnceCell<Vec<TraceabilityEntry>>,
    plugins: Mutex<PluginEntries>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Defaults {
    pub fn new(git_config: fn(&str) -> Option<String>) -> Self {
        Self {
            git_config,
            git: OnceCell::new(),
            plugins: Mutex::default(),
        }
    }

    /// The Git Identity, Read Once per Host From Git's Own Configuration.
    async fn git(&self) -> &[TraceabilityEntry] {
        self.git
            .get_or_init(|| async {
                let git_config = self.git_config;
                tokio::task::spawn_blocking(move || {
                    let section = "Git Identity";
                    [("name", "Name", "user.name"), ("email", "Email", "user.email")]
                        .into_iter()
                        .filter_map(|(identifier, label, key)| {
                            git_config(key).map(|found| entry(&format!("git.{identifier}"), label, text(found), section, SOURCE))
                        })
                        .collect()
                })
                .await
                .unwrap_or_default()
            })
            .await
    }

    /// What a Ready Plugin Contributes, Read Once per Plugin Start; a Failed Read Is Retried by the Next Execution.
    async fn plugin(&self, resources: &Resources, plugin: &PluginEntry) -> Option<Vec<TraceabilityEntry>> {
        let description = plugin.description.as_ref()?;
        let section = description.declarations.as_ref()?.sections.iter().find(|section| section.r#type == SECTION)?;
        let key = (plugin.name.clone(), description.started_at);
        if let Some(entries) = self.plugins.lock().ok()?.get(&key) {
            return Some(entries.clone());
        }
        let contribution = TraceabilityContribution::decode(section.payload.as_slice()).ok()?;
        let read = resources.context.operations.call_encoded(&contribution.read, TraceabilityReadRequest {}.encode_to_vec()).await;
        let entries = match read.map(|payload| TraceabilityReadResponse::decode(payload.as_slice())) {
            Ok(Ok(response)) => response.entries,
            Ok(Err(error)) => {
                tracing::warn!(plugin = %plugin.name, %error, "Read Plugin Traceability: Its Answer Did Not Decode");
                return None;
            }
            Err(error) => {
                tracing::warn!(plugin = %plugin.name, %error, "Read Plugin Traceability: The Execution Runs Without It");
                return None;
            }
        };
        let entries = entries
            .into_iter()
            .filter_map(|mut entry| {
                let metadata = entry.metadata.as_mut().filter(|metadata| !metadata.identifier.is_empty())?;
                metadata.identifier = format!("{}.{}", description.id, metadata.identifier);
                entry.source = description.id.clone();
                Some(entry)
            })
            .collect::<Vec<_>>();
        self.plugins.lock().ok()?.insert(key, entries.clone());
        Some(entries)
    }
}

/* === Public Functions === */

/// Write the Application's, the Operator's and Every Ready Plugin's Default Traceability Before the Execution's First Step.
///
/// Defaults never fail a run: an entry that cannot be written is logged and the execution continues without it.
pub async fn write(resources: &Resources) {
    let context = &resources.context;
    let defaults = &context.traceability;
    let application = context.host.appearance().app_name;
    let identity = context.host.identity();
    let mut entries = vec![entry("version", "Version", text(env!("CARGO_PKG_VERSION").into()), &application, SOURCE)];
    if !identity.build.channel.is_empty() {
        entries.push(entry("channel", "Channel", text(identity.build.channel.clone()), &application, SOURCE));
    }
    if let Ok(cut) = resources.store.cut(&resources.execution) {
        entries.push(entry("operator", "Operator", text(cut.execution.operator), &application, SOURCE));
        entries.push(entry("machine", "Machine", text(cut.execution.machine), &application, SOURCE));
    }
    for entry in &mut entries {
        if let Some(metadata) = entry.metadata.as_mut() {
            metadata.identifier = format!("{SOURCE}.{}", metadata.identifier);
        }
    }
    entries.extend(defaults.git().await.iter().cloned());
    match context.host.plugins().await {
        Ok(plugins) => {
            for plugin in plugins.iter().filter(|plugin| plugin.state == PluginState::Ready as i32) {
                entries.extend(defaults.plugin(resources, plugin).await.unwrap_or_default());
            }
        }
        Err(error) => tracing::warn!(%error, "Read Plugin Traceability: List the Plugins"),
    }
    let now = resources.clock.now_ns();
    for value in entries {
        let identifier = value.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();
        let saved = resources
            .store
            .set_resource_value(
                &resources.execution,
                &format!("traceability/{identifier}"),
                &0_u64.to_be_bytes(),
                &format!("default:{identifier}"),
                dokime_storage::Evidence {
                    kind: "traceability".into(),
                    payload: value.encode_to_vec(),
                    source_ns: now,
                    receipt_ns: now,
                    ..Default::default()
                },
            )
            .await;
        if let Err(error) = saved {
            tracing::warn!(entry = %identifier, %error, "Write Default Traceability: The Execution Runs Without It");
        }
    }
}

/* === Private Functions === */

fn entry(identifier: &str, label: &str, value: Value, section: &str, source: &str) -> TraceabilityEntry {
    TraceabilityEntry {
        metadata: Some(Metadata {
            identifier: identifier.into(),
            label: label.into(),
            ..Default::default()
        }),
        value: Some(value),
        source: source.into(),
        section: section.into(),
        ..Default::default()
    }
}

fn text(text: String) -> Value {
    Value { kind: Some(value::Kind::Text(text)) }
}

/* === Tests === */
