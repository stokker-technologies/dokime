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
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// Third Party Imports
use harmos_protocol::host::{PluginEntry, PluginState};
use harmos_runtime::operations::EncodedInvocation;
use prost::Message;
use tokio::sync::OnceCell;
use tokio::task::JoinSet;

// Local Imports
use crate::host::{Context, complete, content, files, views::hex};
use crate::{Error, Resources, Result};
use dokime_protocol::host::{FilesGetRequest, content::ArtifactsCreateRequest};
use dokime_protocol::model::{ArtifactScope, FileSource, TestCase, TestCaseTemplate};
use dokime_protocol::model::{Metadata, TraceabilityContribution, TraceabilityEntry, Value, value};
use dokime_protocol::plugin::{TraceabilityReadRequest, TraceabilityReadResponse};

/* === Constants === */

/// The Catalog Section a Plugin Declares Its Default Traceability In.
pub const SECTION: &str = "dokime.model.v1.TraceabilityContribution";

/// The Source Recorded on the Application's Own Entries.
const SOURCE: &str = "dokime";

/// Who Ran the Execution; the Host Plugin Records the Machine, Since One Operator Can Run Several Hosts.
const IDENTITY: &str = "Identity";

/* === Macros === */

/* === Type Aliases === */

type PluginEntries = (Option<prost_types::Timestamp>, Arc<OnceCell<Vec<TraceabilityEntry>>>);

/* === Structs === */

/// Facts Read Once per Host and per Plugin Start, Then Written Into Every Execution.
pub struct Defaults {
    /// Reads One Key of the User's Global Git Configuration; the Host Owns How Child Processes Start.
    git_config: fn(&str) -> Option<String>,
    git: OnceCell<Vec<TraceabilityEntry>>,
    plugins: Mutex<HashMap<String, PluginEntries>>,
}

// Dropping an Encoded Invocation Alone Leaves the Plugin Running.
struct PendingRead(EncodedInvocation);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Drop for PendingRead {
    fn drop(&mut self) {
        if !self.0.status().phase().is_terminal() {
            self.0.request_cancel();
        }
    }
}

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
                    [("name", "Git Name", "user.name"), ("email", "Git Email", "user.email")]
                        .into_iter()
                        .filter_map(|(identifier, label, key)| {
                            git_config(key).map(|found| entry(&format!("git.{identifier}"), label, text(found), IDENTITY, SOURCE))
                        })
                        .collect()
                })
                .await
                .unwrap_or_default()
            })
            .await
    }

    /// What a Ready Plugin Contributes, Read Once per Plugin Start; a Failed Read Is Retried by the Next Execution.
    async fn plugin(
        &self, plugin: &PluginEntry, timeout: Duration, read: impl AsyncFnOnce(&str) -> Result<TraceabilityReadResponse>,
    ) -> Option<Vec<TraceabilityEntry>> {
        let description = plugin.description.as_ref()?;
        let section = description.declarations.as_ref()?.sections.iter().find(|section| section.r#type == SECTION)?;
        let contribution = TraceabilityContribution::decode(section.payload.as_slice()).ok()?;
        if contribution.read != format!("{}.traceability.read", description.id) {
            tracing::warn!(plugin = %plugin.name, operation = %contribution.read, "Read Plugin Traceability: Unexpected Operation");
            return None;
        }
        let cell = {
            let mut plugins = self.plugins.lock().ok()?;
            let (start, cell) = plugins.entry(plugin.name.clone()).or_default();
            if *start != description.started_at {
                *start = description.started_at;
                *cell = Arc::default();
            }
            cell.clone()
        };
        let init = || async {
            let mut response = read(&contribution.read).await?;
            response.entries.retain_mut(|entry| {
                let id = entry.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
                if let Err(error) = super::set::validate(id, entry) {
                    tracing::warn!(plugin = %plugin.name, entry = %id, %error, "Read Plugin Traceability: Skip Invalid Entry");
                    return false;
                }
                let metadata = entry.metadata.as_mut().unwrap();
                if metadata.label.is_empty() {
                    metadata.label.clone_from(&metadata.identifier);
                }
                metadata.identifier = format!("{}.{}", description.id, metadata.identifier);
                if metadata.identifier.starts_with("inputs.") {
                    tracing::warn!(entry = %metadata.identifier, "Read Plugin Traceability: Choose an Identifier Outside the Reserved 'inputs.' Namespace");
                    return false;
                }
                entry.source.clone_from(&description.id);
                true
            });
            Ok(response.entries)
        };
        match complete(&contribution.read, timeout, cell.get_or_try_init(init)).await {
            Ok(entries) => Some(entries.clone()),
            Err(error) => {
                tracing::warn!(plugin = %plugin.name, %error, "Read Plugin Traceability: The Execution Runs Without It");
                None
            }
        }
    }
}

/* === Public Functions === */

/// Attach the Frozen Inputs Before Invoking Any Plugin Handler.
pub async fn inputs(resources: &Resources, template: &TestCaseTemplate, case: &TestCase) -> Result<()> {
    let context = &resources.context;
    for (name, value) in &case.parameters {
        let Some(value::Kind::File(input)) = &value.kind else { continue };
        let metadata = template
            .parameters
            .iter()
            .filter_map(|p| p.metadata.as_ref())
            .find(|m| m.identifier == *name)
            .ok_or_else(|| Error::Invalid(format!("Record Inputs: Declare Parameter {name}")))?;
        let source = match input.source() {
            FileSource::Default => "Default",
            FileSource::Uploaded => "Uploaded",
            _ => return Err(Error::Invalid(format!("Record Inputs: Resolve the Source of {name}"))),
        };
        if files::default::invalid_name(name) || files::default::invalid_name(&input.name) {
            return Err(Error::Invalid(format!("Record Inputs: Supply Safe Names for {name}")));
        }
        let file = input
            .file
            .as_ref()
            .filter(|file| file.sha256 == input.sha256 && file.length == input.size_bytes)
            .ok_or_else(|| Error::Invalid(format!("Record Inputs: Restore the Published File for {name}")))?;
        let identifier = format!("inputs.{name}");
        {
            let _guard = context.administration.lock().await;
            files::get::handle(context, FilesGetRequest { file: Some(file.clone()), at: None })
                .await
                .map_err(|e| Error::Precondition(format!("Record Inputs: Restore {name} Before Starting: {e}")))?;
            content::attach_artifact(
                context,
                ArtifactsCreateRequest {
                    file: Some(file.clone()),
                    scope: Some(ArtifactScope {
                        execution_id: Some(resources.execution.clone()),
                        ..Default::default()
                    }),
                    filename: format!("Inputs/{name}/{}", input.name),
                    content_type: input.media_type.clone(),
                    request_id: identifier.clone(),
                    ..Default::default()
                },
                true,
            )
            .await
            .map_err(|error| Error::Precondition(format!("Record Inputs: Attach {name} Before Starting: {error}")))?;
        }
        let value = text(format!("{} · {source} · SHA-256 {}", input.name, hex(&file.sha256)));
        save(resources, &identifier, entry(&identifier, &metadata.label, value, "Inputs", SOURCE), resources.clock.now_ns()).await?;
    }
    Ok(())
}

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
    for entry in &mut entries {
        if let Some(metadata) = entry.metadata.as_mut() {
            metadata.identifier = format!("{SOURCE}.{}", metadata.identifier);
        }
    }
    if let Ok(cut) = resources.store.cut(&resources.execution)
        && !cut.execution.operator.is_empty()
    {
        entries.push(entry("identity.operator", "Operator", text(cut.execution.operator), IDENTITY, SOURCE));
    }
    entries.extend(defaults.git().await.iter().cloned());
    match context.host.plugins().await {
        Ok(plugins) => {
            let mut reads = JoinSet::new();
            for (position, plugin) in plugins.into_iter().filter(|plugin| plugin.state == PluginState::Ready as i32).enumerate() {
                let context = context.clone();
                reads.spawn(async move {
                    let read = async |operation: &str| read(&context, operation).await;
                    (position, context.traceability.plugin(&plugin, context.settings.read_timeout, read).await)
                });
            }
            // Filed in Plugin Order, So Sections Keep Their Places Whichever Read Finishes First.
            let mut contributed = BTreeMap::new();
            while let Some(result) = reads.join_next().await {
                match result {
                    Ok((position, values)) => drop(contributed.insert(position, values.unwrap_or_default())),
                    Err(error) => tracing::warn!(%error, "Read Plugin Traceability: Join the Reader"),
                }
            }
            entries.extend(contributed.into_values().flatten());
        }
        Err(error) => tracing::warn!(%error, "Read Plugin Traceability: List the Plugins"),
    }
    let now = resources.clock.now_ns();
    for value in entries {
        let identifier = value.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();
        if let Err(error) = save(resources, &identifier, value, now).await {
            tracing::warn!(entry = %identifier, %error, "Write Default Traceability: The Execution Runs Without It");
        }
    }
}

/* === Private Functions === */

async fn read(context: &Context, operation: &str) -> Result<TraceabilityReadResponse> {
    let native = |source| Error::Native {
        action: "Read Plugin Traceability",
        source,
    };
    let invocation = context.operations.submit_encoded(operation, TraceabilityReadRequest {}.encode_to_vec()).map_err(native)?;
    let mut pending = PendingRead(invocation);
    let payload = (&mut pending.0).await.map_err(native)?;
    Ok(TraceabilityReadResponse::decode(payload.as_slice())?)
}

async fn save(resources: &Resources, identifier: &str, value: TraceabilityEntry, now: i64) -> Result<()> {
    resources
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
        .await?;
    Ok(())
}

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

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::ValueList;
    use harmos_protocol::host::PluginDescription;
    use harmos_protocol::model::{Declarations, Section};

    fn plugin(operation: &str) -> PluginEntry {
        let metadata = Section {
            r#type: "dokime.model.v1.Metadata".into(),
            payload: Metadata::new("meter", "Meter").encode_to_vec(),
        };
        let contribution = TraceabilityContribution { read: operation.into() };
        let traceability = Section {
            r#type: SECTION.into(),
            payload: contribution.encode_to_vec(),
        };
        PluginEntry {
            name: "instrument".into(),
            description: Some(PluginDescription {
                id: "meter".into(),
                declarations: Some(Declarations {
                    sections: vec![metadata, traceability],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_timeout_allows_a_retry_shared_until_restart() {
        let defaults = Defaults::new(|_| None);
        let mut plugin = plugin("meter.traceability.read");
        let timeout = Duration::from_secs(1);
        let slow = async |_: &str| {
            tokio::time::sleep(timeout * 2).await;
            Ok(TraceabilityReadResponse::default())
        };
        assert!(defaults.plugin(&plugin, timeout, slow).await.is_none());
        let (first, second) = tokio::join!(
            biased;
            defaults.plugin(&plugin, timeout, async |_| {
                tokio::task::yield_now().await;
                Ok(TraceabilityReadResponse { entries: vec![entry("model", "Model", text("A".into()), "", "")] })
            }),
            defaults.plugin(&plugin, timeout, async |_| panic!("Repeated the Read")),
        );
        assert_eq!(first.as_ref().unwrap().len(), 1);
        assert_eq!(first, second);
        plugin.description.as_mut().unwrap().started_at = Some(prost_types::Timestamp::default());
        let restarted = defaults.plugin(&plugin, timeout, async |_| Ok(TraceabilityReadResponse::default())).await;
        assert_eq!(restarted, Some(Vec::new()));
        assert_eq!(defaults.plugins.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn only_the_declared_reader_can_supply_valid_local_entries() {
        let defaults = Defaults::new(|_| None);
        let timeout = Duration::from_secs(1);
        let other = plugin("other.traceability.read");
        assert!(defaults.plugin(&other, timeout, async |_| panic!("Called Another Operation")).await.is_none());
        let valid = entry("model", "", text("A".into()), "Instrument", "");
        let mut missing = valid.clone();
        missing.value = None;
        let mut invalid = valid.clone();
        let list = ValueList { values: vec![Value::default()] };
        invalid.metadata.as_mut().unwrap().attributes.insert("range".into(), Value { kind: Some(value::Kind::List(list)) });
        let response = TraceabilityReadResponse { entries: vec![missing, invalid, valid] };
        let entries = defaults.plugin(&plugin("meter.traceability.read"), timeout, async |_| Ok(response)).await;
        assert_eq!(entries, Some(vec![entry("meter.model", "model", text("A".into()), "Instrument", "meter")]));
    }
}
