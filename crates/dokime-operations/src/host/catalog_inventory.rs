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
use harmos_protocol::host::{PluginEntry, PluginState};
use harmos_protocol::model::Declarations;
use prost::Message;
use prost_reflect::{DescriptorPool, FieldDescriptor, Kind, MessageDescriptor};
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
            let types =
                catalog.types.clone().ok_or_else(|| Error::Invalid("Browse Declarations: Reconnect with Message Descriptors".into()))?;
            let pool = DescriptorPool::from_file_descriptor_set(types).map_err(|error| Error::Invalid(error.to_string()))?;
            for section in &catalog.sections {
                if section.r#type != "dokime.model.v1.RecordContracts" {
                    continue;
                }
                for record in dokime_protocol::model::RecordContracts::decode(section.payload.as_slice())?.records {
                    let id = record.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();
                    let descriptor = pool.get_message_by_name(&record.message).ok_or_else(|| {
                        Error::Invalid(format!(
                            "Browse {}: Rebuild Its Message Descriptors",
                            record
                                .metadata
                                .as_ref()
                                .map(|metadata| metadata.label.as_str())
                                .filter(|label| !label.is_empty())
                                .map_or_else(|| "a Record".into(), |label| format!("Record {label}"))
                        ))
                    })?;
                    let schema = dokime_protocol::host::RecordSchema {
                        record_type: id.clone(),
                        message_name: record.message,
                        schema_version: 1,
                        metadata: record.metadata,
                        fields: fields(&descriptor),
                    };
                    if records.insert(id, schema).is_some() {
                        return Err(Error::Invalid("Browse Records: Give Admitted Record Contracts Unique Identifiers".into()));
                    }
                }
            }
            for stream in &catalog.streams {
                let descriptor = pool
                    .get_message_by_name(&stream.row)
                    .ok_or_else(|| Error::Invalid(format!("Browse Stream {}: Rebuild Its Row Descriptors", stream.id)))?;
                let schema = dokime_protocol::host::TelemetrySchema {
                    stream: stream.id.clone(),
                    message_name: stream.row.clone(),
                    schema_version: 1,
                    columns: fields(&descriptor),
                    metadata: Some(dokime_protocol::model::Metadata {
                        identifier: stream.id.clone(),
                        // SDKs Declare a Stream's Label as Its Description; Plugin Check Refuses Streams Without One.
                        label: stream.description.clone(),
                        ..Default::default()
                    }),
                };
                if streams.insert(stream.id.clone(), schema).is_some() {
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

fn fields(descriptor: &MessageDescriptor) -> Vec<dokime_protocol::host::SchemaField> {
    descriptor
        .fields()
        .map(|field| dokime_protocol::host::SchemaField {
            metadata: Some(dokime_protocol::model::Metadata {
                identifier: field.name().into(),
                label: field.name().into(),
                ..Default::default()
            }),
            value_type: value_type(&field) as i32,
            required: !field.supports_presence(),
            nullable: field.supports_presence(),
        })
        .collect()
}

fn value_type(field: &FieldDescriptor) -> dokime_protocol::model::ValueType {
    if field.is_list() || field.is_map() {
        return dokime_protocol::model::ValueType::List;
    }
    match field.kind() {
        Kind::Bool => dokime_protocol::model::ValueType::Boolean,
        Kind::Int32 | Kind::Int64 | Kind::Sint32 | Kind::Sint64 | Kind::Sfixed32 | Kind::Sfixed64 | Kind::Enum(_) => {
            dokime_protocol::model::ValueType::Integer
        }
        Kind::Uint32 | Kind::Uint64 | Kind::Fixed32 | Kind::Fixed64 => dokime_protocol::model::ValueType::UnsignedInteger,
        Kind::Double | Kind::Float => dokime_protocol::model::ValueType::Number,
        Kind::String => dokime_protocol::model::ValueType::Text,
        Kind::Bytes => dokime_protocol::model::ValueType::Bytes,
        Kind::Message(message) if message.full_name() == "google.protobuf.Timestamp" => dokime_protocol::model::ValueType::Datetime,
        Kind::Message(_) => dokime_protocol::model::ValueType::Bytes,
    }
}

/* === Tests === */
