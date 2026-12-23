/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Client gRPC Services

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::model::{Suite, Suites};
use dokime_storage::FrozenCatalog;
use harmos_protocol::host::{PluginEntry, PluginState};
use harmos_protocol::model::Declarations;
use prost::Message;
use std::collections::BTreeMap;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(crate) struct Inventory {
    pub suites: Vec<(String, Suite)>,
    pub records: Vec<dokime_protocol::host::RecordSchema>,
    pub streams: Vec<dokime_protocol::host::TelemetrySchema>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Inventory {
    pub async fn read(context: &Context) -> Result<Self> {
        let plugins = context.host.plugins().await?;
        let mut catalogs = Vec::new();
        for plugin in plugins.iter().filter(|plugin| plugin.state == PluginState::Ready as i32) {
            catalogs.push(
                plugin
                    .description
                    .as_ref()
                    .and_then(|description| description.declarations.clone())
                    .ok_or_else(|| Error::Invalid("Browse Declarations: Reconnect the Plugin with Its Declarations".into()))?,
            );
        }
        Self::from_catalogs(catalogs, suites(&plugins)?)
    }

    pub fn captured(context: &Context, parent: &str) -> Result<Self> {
        let snapshot = context.host.store().metadata(parent)?;
        let catalog = Declarations::decode(snapshot.execution.catalog.as_slice())?;
        Self::from_catalogs(vec![catalog], Vec::new())
    }

    fn from_catalogs(catalogs: Vec<Declarations>, suites: Vec<(String, Suite)>) -> Result<Self> {
        let mut records = BTreeMap::new();
        let mut streams = BTreeMap::new();
        for catalog in catalogs {
            let catalog = FrozenCatalog::new(catalog)?;
            let pool = catalog
                .pool
                .ok_or_else(|| Error::Invalid("Browse Declarations: Reconnect with Message Descriptors".into()))?
                .map_err(Error::Invalid)?;
            for schema in catalog.schemas.records {
                if pool.get_message_by_name(&schema.message_name).is_none() {
                    let label = schema.metadata.map(|metadata| metadata.label).filter(|label| !label.is_empty());
                    let record = label.map_or_else(|| "a Record".into(), |label| format!("Record {label}"));
                    return Err(Error::Invalid(format!("Browse {record}: Rebuild Its Message Descriptors")));
                }
                if records.insert(schema.record_type.clone(), schema).is_some() {
                    return Err(Error::Invalid("Browse Records: Give Admitted Record Contracts Unique Identifiers".into()));
                }
            }
            for schema in catalog.schemas.streams {
                if pool.get_message_by_name(&schema.message_name).is_none() {
                    return Err(Error::Invalid(format!("Browse Stream {}: Rebuild Its Row Descriptors", schema.stream)));
                }
                if streams.insert(schema.stream.clone(), schema).is_some() {
                    return Err(Error::Invalid("Browse Streams: Give Admitted Streams Unique Identifiers".into()));
                }
            }
        }
        Ok(Self {
            suites,
            records: records.into_values().collect(),
            streams: streams.into_values().collect(),
        })
    }
}

/* === Public Functions === */

/// Decode the same snapshot that supplied plugin readiness. The host's status watch may still be catching up.
pub fn suites(plugins: &[PluginEntry]) -> Result<Vec<(String, Suite)>> {
    let mut suites = Vec::new();
    for plugin in plugins {
        // An offline plugin keeps its last reported suites until it registers again.
        let unavailable = match PluginState::try_from(plugin.state) {
            Ok(PluginState::Ready) => false,
            Ok(PluginState::Offline) => true,
            _ => continue,
        };
        let Some(catalog) = plugin.description.as_ref().and_then(|description| description.declarations.as_ref()) else {
            continue;
        };
        for section in catalog.sections.iter().filter(|section| section.r#type == "dokime.model.v1.Suites") {
            let declarations = Suites::decode(section.payload.as_slice())?;
            suites.extend(declarations.suites.into_iter().map(|suite| (plugin.name.clone(), Suite { unavailable, ..suite })));
        }
    }
    suites.sort_by(|left, right| {
        left.1.metadata.as_ref().map(|metadata| &metadata.identifier).cmp(&right.1.metadata.as_ref().map(|metadata| &metadata.identifier))
    });
    Ok(suites)
}

/* === Private Functions === */

/* === Tests === */
