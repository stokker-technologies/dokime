/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Frozen Execution Catalogs

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};

// Third Party Imports
use dokime_protocol::host::{FrozenSchemas, RecordSchema, SchemaField, TelemetrySchema};
use dokime_protocol::model::{
    Aggregate, DataExpression, ExpressionSource, FieldContract, FieldReference, Metadata, Parameter, Plot, RecordContracts,
    StreamContracts, Suites, ValueType, data_expression, written_streams,
};
use harmos_protocol::model::Declarations;
use prost::{DecodeError, Message};
use prost_reflect::{DescriptorPool, FieldDescriptor, Kind, MessageDescriptor};
use sha2::{Digest, Sha256};

// Local Imports
use crate::Store;

/* === Constants === */

/// Catalogs Kept Decoded; a Host Reads Few Executions at Once.
const RETAINED: usize = 8;

/* === Macros === */

/* === Type Aliases === */

/// The Latest Catalogs Read, Most Recent First, Keyed by Their Encoding.
pub(crate) type FrozenCatalogs = Mutex<VecDeque<(Vec<u8>, Arc<FrozenCatalog>)>>;

/* === Structs === */

/// An Execution's Frozen Catalog, Decoded With the Pool of Its Message Types.
pub struct FrozenCatalog {
    pub declarations: Declarations,
    /// Absent When the Catalog Declares No Types; the Pool's Error When They Do Not Resolve.
    pub pool: Option<Result<DescriptorPool, String>>,
    /// Every Declared Record and Stream With Its Fields, Each Carrying the Label and Unit Its Plugin Declared.
    pub schemas: FrozenSchemas,
    /// Every Template's Declared Parameters, by Template.
    parameters: BTreeMap<String, Vec<Parameter>>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl FrozenCatalog {
    /// Decode a Catalog and Resolve Its Types Without Keeping Them.
    pub fn decode(catalog: &[u8]) -> Result<Self, DecodeError> {
        Self::new(Declarations::decode(catalog)?)
    }

    pub fn new(mut declarations: Declarations) -> Result<Self, DecodeError> {
        for stream in written_streams(&declarations)? {
            if !declarations.streams.iter().any(|declared| declared.id == stream.id) {
                declarations.streams.push(stream);
            }
        }
        let pool =
            declarations.types.clone().map(|types| DescriptorPool::from_file_descriptor_set(types).map_err(|error| error.to_string()));
        let schemas = schemas(&declarations, pool.as_ref().and_then(|pool| pool.as_ref().ok()))?;
        let mut parameters = BTreeMap::new();
        for section in declarations.sections.iter().filter(|section| section.r#type == "dokime.model.v1.Suites") {
            for template in Suites::decode(section.payload.as_slice())?.suites.into_iter().flat_map(|suite| suite.templates) {
                parameters.insert(template.metadata.unwrap_or_default().identifier, template.parameters);
            }
        }
        Ok(Self { declarations, pool, schemas, parameters })
    }

    /// The Declared Label, Message Name and Fields of a Stream or Record.
    fn declared(&self, source: ExpressionSource<'_>) -> Option<(&Option<Metadata>, &str, &[SchemaField])> {
        match source {
            ExpressionSource::Stream(id) => {
                let stream = self.schemas.streams.iter().find(|stream| stream.stream == id)?;
                Some((&stream.metadata, &stream.message_name, &stream.columns))
            }
            ExpressionSource::Record(id) => {
                let record = self.schemas.records.iter().find(|record| record.record_type == id)?;
                Some((&record.metadata, &record.message_name, &record.fields))
            }
        }
    }

    /// The Message a Declared Stream or Record Carries.
    pub fn message(&self, source: ExpressionSource<'_>) -> Option<&str> {
        self.declared(source).map(|(_, message, _)| message)
    }

    /// The Declared Label of a Field, Absent When Its Plugin Named Only the Field.
    fn label(&self, source: ExpressionSource<'_>, field: &str) -> Option<&str> {
        let field = self.declared(source)?.2.iter().find(|entry| identifier(entry) == field)?;
        field.metadata.as_ref().map(|metadata| metadata.label.as_str()).filter(|label| *label != identifier(field))
    }

    /// A Parameter as Its Template Declares It.
    pub fn parameter(&self, template: Option<&str>, identifier: &str) -> Option<&Parameter> {
        let declared = self.parameters.get(template?)?;
        declared.iter().find(|parameter| parameter.metadata.as_ref().is_some_and(|metadata| metadata.identifier == identifier))
    }

    /// The Unit an Expression's Values Carry: Its Parameter's, or Its Field's Through Sampling and Aggregation; None for
    /// Arithmetic and Counts.
    pub fn unit(&self, template: Option<&str>, expression: &DataExpression) -> String {
        if let Some(data_expression::Kind::Parameter(identifier)) = &expression.kind {
            return self.parameter(template, identifier).map(|parameter| parameter.unit.clone()).unwrap_or_default();
        }
        let Some((reference, source)) = measured(expression) else { return String::new() };
        let declared = self.declared(source).and_then(|(_, _, fields)| fields.iter().find(|entry| identifier(entry) == reference.field));
        declared.map(|field| field.unit.clone()).unwrap_or_default()
    }

    /// Give Every Unlabelled Value of a Plot the Label Its Plugin Declared.
    pub fn describe(&self, template: Option<&str>, plot: &mut Plot) {
        let mut taken = BTreeMap::<String, usize>::new();
        for y in plot.traces.iter().filter_map(|trace| trace.y.as_ref()) {
            let label = if y.label.is_empty() { self.inherited(template, y).map(str::to_owned) } else { Some(y.label.clone()) };
            *taken.entry(label.unwrap_or_default()).or_default() += 1;
        }
        for trace in &mut plot.traces {
            if let Some(y) = trace.y.as_mut().filter(|y| y.label.is_empty())
                && let Some(label) = self.inherited(template, y)
            {
                // Traces of Several Streams Share Field Labels, So Each Also Names Its Stream.
                let source = measured(y).and_then(|(_, source)| self.declared(source)?.0.as_ref()).map(|metadata| metadata.label.as_str());
                y.label = match source.filter(|source| taken[label] > 1 && !source.is_empty()) {
                    Some(source) => format!("{source} {label}"),
                    None => label.to_owned(),
                };
            }
        }
        let grid = plot.grid.iter_mut().flat_map(|grid| [&mut grid.row, &mut grid.column, &mut grid.frame]);
        for expression in [&mut plot.x, &mut plot.series_by, &mut plot.cell, &mut plot.facet]
            .into_iter()
            .chain(grid)
            .chain(plot.traces.iter_mut().flat_map(|trace| [&mut trace.z, &mut trace.color]))
            .flatten()
            .filter(|expression| expression.label.is_empty())
        {
            if let Some(label) = self.inherited(template, expression) {
                expression.label = label.to_owned();
            }
        }
    }

    fn inherited(&self, template: Option<&str>, expression: &DataExpression) -> Option<&str> {
        if let Some(data_expression::Kind::Parameter(identifier)) = &expression.kind {
            return self.parameter(template, identifier)?.metadata.as_ref().map(|metadata| metadata.label.as_str());
        }
        let (reference, source) = measured(expression)?;
        self.label(source, &reference.field)
    }
}

impl Store {
    /// An Execution's Frozen Catalog; a Frozen Catalog Never Changes, So the Latest Read Are Decoded Only Once.
    pub fn frozen_catalog(&self, catalog: &[u8]) -> Result<Arc<FrozenCatalog>, DecodeError> {
        let mut entries = self.frozen.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = match entries.iter().position(|(bytes, _)| bytes == catalog) {
            Some(index) => entries.remove(index).expect("a found catalog stays retained under the lock"),
            None => (catalog.to_vec(), Arc::new(FrozenCatalog::decode(catalog)?)),
        };
        let found = entry.1.clone();
        entries.push_front(entry);
        entries.truncate(RETAINED);
        Ok(found)
    }
}

/* === Public Functions === */

/// The Record and Stream Schemas an Execution Froze in Its Catalog, as the Host Serves and the Archive Projects Them.
pub fn frozen_schemas(catalog: &[u8]) -> Result<FrozenSchemas, DecodeError> {
    Ok(FrozenCatalog::decode(catalog)?.schemas)
}

/* === Private Functions === */

fn schemas(declarations: &Declarations, pool: Option<&DescriptorPool>) -> Result<FrozenSchemas, DecodeError> {
    let mut contracts = BTreeMap::new();
    let mut records = Vec::new();
    for section in &declarations.sections {
        match section.r#type.as_str() {
            "dokime.model.v1.RecordContracts" => records.extend(RecordContracts::decode(section.payload.as_slice())?.records),
            "dokime.model.v1.StreamContracts" => contracts.extend(
                StreamContracts::decode(section.payload.as_slice())?.streams.into_iter().map(|stream| (stream.identifier, stream.fields)),
            ),
            _ => (),
        }
    }
    let described = |message: &str, contracts: &[FieldContract]| {
        pool.and_then(|pool| pool.get_message_by_name(message)).map(|message| fields(&message, contracts)).unwrap_or_default()
    };
    Ok(FrozenSchemas {
        digest: Sha256::digest(declarations.types.clone().unwrap_or_default().encode_to_vec()).to_vec(),
        records: records
            .into_iter()
            .map(|contract| RecordSchema {
                record_type: contract.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default(),
                schema_version: 1,
                fields: described(&contract.message, &contract.fields),
                metadata: contract.metadata,
                message_name: contract.message,
            })
            .collect(),
        streams: declarations
            .streams
            .iter()
            .map(|stream| TelemetrySchema {
                stream: stream.id.clone(),
                message_name: stream.row.clone(),
                schema_version: 1,
                columns: described(&stream.row, contracts.get(&stream.id).map_or(&[], Vec::as_slice)),
                // SDKs Declare a Stream's Label as Its Description; Plugin Check Refuses Streams Without One.
                metadata: Some(Metadata {
                    identifier: stream.id.clone(),
                    label: stream.description.clone(),
                    ..Default::default()
                }),
            })
            .collect(),
    })
}

/// The Field an Expression's Values Are Measured In and Its Source, Through Sampling and Value-Keeping Aggregates.
fn measured(expression: &DataExpression) -> Option<(&FieldReference, ExpressionSource<'_>)> {
    match expression.kind.as_ref()? {
        data_expression::Kind::Stream(reference) => Some((reference, ExpressionSource::Stream(&reference.identifier))),
        data_expression::Kind::Record(reference) => Some((reference, ExpressionSource::Record(&reference.identifier))),
        data_expression::Kind::Aggregate(aggregate) if aggregate.kind() != Aggregate::Count => measured(aggregate.input.as_deref()?),
        data_expression::Kind::Transform(transform)
            if matches!(
                transform.kind,
                Some(
                    dokime_protocol::model::transform_expression::Kind::At(_)
                        | dokime_protocol::model::transform_expression::Kind::PerCase(_)
                )
            ) =>
        {
            measured(transform.input.as_deref()?)
        }
        _ => None,
    }
}

fn identifier(field: &SchemaField) -> &str {
    field.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str())
}

fn fields(message: &MessageDescriptor, contracts: &[FieldContract]) -> Vec<SchemaField> {
    message
        .fields()
        .map(|field| {
            let contract = contracts.iter().find(|contract| contract.identifier == field.name());
            SchemaField {
                metadata: Some(Metadata {
                    identifier: field.name().into(),
                    label: contract
                        .map(|contract| contract.label.as_str())
                        .filter(|label| !label.is_empty())
                        .unwrap_or(field.name())
                        .into(),
                    ..Default::default()
                }),
                value_type: value_type(&field) as i32,
                required: !field.supports_presence(),
                nullable: field.supports_presence(),
                unit: contract.map(|contract| contract.unit.clone()).unwrap_or_default(),
            }
        })
        .collect()
}

fn value_type(field: &FieldDescriptor) -> ValueType {
    if field.is_list() || field.is_map() {
        return ValueType::List;
    }
    match field.kind() {
        Kind::Bool => ValueType::Boolean,
        Kind::Int32 | Kind::Int64 | Kind::Sint32 | Kind::Sint64 | Kind::Sfixed32 | Kind::Sfixed64 | Kind::Enum(_) => ValueType::Integer,
        Kind::Uint32 | Kind::Uint64 | Kind::Fixed32 | Kind::Fixed64 => ValueType::UnsignedInteger,
        Kind::Double | Kind::Float => ValueType::Number,
        Kind::String => ValueType::Text,
        Kind::Bytes => ValueType::Bytes,
        Kind::Message(message) if message.full_name() == "google.protobuf.Timestamp" => ValueType::Datetime,
        Kind::Message(_) => ValueType::Bytes,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{FrozenCatalog, RETAINED, Store};
    use dokime_protocol::model::{DataExpression, FieldContract, FieldReference, Plot, StreamContract, StreamContracts, Trace};
    use harmos_protocol::model::{Declarations, Section, StreamDeclaration};
    use prost::Message;
    use prost_types::field_descriptor_proto::Type;
    use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet};
    use std::sync::Arc;

    fn catalog(stream: usize) -> Vec<u8> {
        Declarations {
            types: Some(FileDescriptorSet {
                file: vec![FileDescriptorProto {
                    name: Some("fixture.proto".into()),
                    package: Some("fixture".into()),
                    message_type: vec![DescriptorProto {
                        name: Some("Row".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
            }),
            streams: vec![StreamDeclaration {
                id: format!("stream.{stream}"),
                row: "fixture.Row".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
        .encode_to_vec()
    }

    #[test]
    fn plots_read_the_labels_and_units_their_plugin_declared() {
        let field = |name: &str, label: &str, unit: &str| FieldContract {
            identifier: name.into(),
            label: label.into(),
            unit: unit.into(),
        };
        let double = |(number, name): (usize, &str)| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number as i32 + 1),
            r#type: Some(Type::Double as i32),
            ..Default::default()
        };
        let mut declarations = Declarations::decode(catalog(0).as_slice()).unwrap();
        declarations.types.as_mut().unwrap().file[0].message_type[0].field =
            ["voltage", "ripple"].into_iter().enumerate().map(double).collect();
        declarations.streams = [("rail", "Output Rail"), ("input", "Input Rail")]
            .map(|(id, label)| StreamDeclaration {
                id: id.into(),
                row: "fixture.Row".into(),
                description: label.into(),
                ..Default::default()
            })
            .into();
        let contracts = StreamContracts {
            streams: ["rail", "input"]
                .map(|identifier| StreamContract {
                    identifier: identifier.into(),
                    fields: vec![field("voltage", "Voltage", "V"), field("ripple", "Ripple", "mV")],
                    ..Default::default()
                })
                .into(),
        };
        declarations.sections = vec![Section {
            r#type: "dokime.model.v1.StreamContracts".into(),
            payload: contracts.encode_to_vec(),
        }];
        let frozen = FrozenCatalog::new(declarations).unwrap();
        let rail = FieldReference::new("rail");

        // Sampling and Aggregation Keep a Field's Unit; Counts and Arithmetic Have None.
        assert_eq!(frozen.unit(None, &rail.field("voltage").at("event", None)), "V");
        assert_eq!(frozen.unit(None, &rail.field("ripple").max()), "mV");
        assert_eq!(frozen.unit(None, &rail.field("voltage").count()), "");
        assert_eq!(frozen.unit(None, &(rail.field("voltage") - rail.field("ripple"))), "");

        // Traces Sharing a Field Label Also Name Their Stream, and a Label the Document States Wins.
        let trace = |y: DataExpression| Trace { y: Some(y), ..Default::default() };
        let mut plot = Plot {
            traces: vec![
                trace(rail.field("voltage")),
                trace(FieldReference::new("input").field("voltage")),
                trace(rail.field("ripple")),
                trace(rail.field("ripple").max().label("Worst Ripple")),
            ],
            ..Default::default()
        };
        frozen.describe(None, &mut plot);
        let labels = plot.traces.iter().map(|trace| trace.y.as_ref().unwrap().label.as_str()).collect::<Vec<_>>();
        assert_eq!(labels, ["Output Rail Voltage", "Input Rail Voltage", "Ripple", "Worst Ripple"]);
    }

    #[test]
    fn reads_share_one_decoded_catalog_until_newer_catalogs_evict_it() -> crate::Result<()> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path())?;
        let (session, _cancellation) = store.read_session()?;

        // Every Read of the Same Frozen Catalog, Through the Store or a Read Session, Shares One Pool.
        let first = store.frozen_catalog(&catalog(0))?;
        assert!(Arc::ptr_eq(&first, &session.frozen_catalog(&catalog(0))?));
        assert!(first.pool.as_ref().unwrap().as_ref().unwrap().get_message_by_name("fixture.Row").is_some());

        // Only the Latest Catalogs Stay Decoded.
        for stream in 1..=RETAINED {
            store.frozen_catalog(&catalog(stream))?;
        }
        assert_eq!(store.frozen.lock().unwrap().len(), RETAINED);
        assert!(!Arc::ptr_eq(&first, &store.frozen_catalog(&catalog(0))?));
        Ok(())
    }
}
