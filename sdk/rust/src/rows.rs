/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stream and Record Declarations

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    any::{self, TypeId},
    marker::PhantomData,
};

// Third Party Imports
use ::harmos::sdk::plugin;
use prost_types::FileDescriptorSet;

// Local Imports
use crate::authoring::{code_name, plugin_member, type_label};
use crate::columns;
use crate::documents::RecordName;
use crate::fields::FieldExpression;
use crate::{DataExpression, Error, FieldContract, FieldReference, Message, Metadata, RecordContract, Result, StreamContract};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// One field a stream or record declares: its name in the message, its label and its unit, empty without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowField {
    pub identifier: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
}

/// A stream or record under its identifier and label: `Rail::stream()`, `LoadPoint::record()`, or a second one with the
/// same fields from `Rail::named("Channel 2", "channel_2")`.
pub struct Named<T: Row> {
    identifier: String,
    label: String,
    marker: PhantomData<fn() -> T>,
}

/// A record type a template or observer writes, as in `records: vec![LoadPoint::record().into()]`. The plugin stores it
/// once under its own name, however many of them list it.
#[derive(Clone)]
pub struct RecordType {
    pub(crate) kind: TypeId,
    pub(crate) name: &'static str,
    pub(crate) contract: RecordContract,
    pub(crate) register: fn(&mut plugin::Registrar<'_>) -> ::harmos::sdk::Result<()>,
}

/// A stream with its message, once its Rust type no longer matters.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct StreamType {
    pub(crate) identifier: String,
    pub(crate) label: String,
    pub(crate) message: String,
    pub(crate) types: FileDescriptorSet,
    pub(crate) fields: Vec<FieldContract>,
    pub(crate) register: fn(&mut plugin::Registrar<'_>) -> ::harmos::sdk::Result<()>,
}

/* === Enums === */

/* === Traits === */

/// What `#[derive(dokime::Stream)]` and `#[derive(dokime::Record)]` declare about a struct.
pub trait Row: Message + Sized {
    /// Stated only when the identifier differs from the struct's name in snake case.
    const IDENTIFIER: Option<&'static str>;
    const LABEL: Option<&'static str>;
    const FIELDS: &'static [RowField];
    #[doc(hidden)]
    const RECORD: bool;

    /// Another stream or record with these fields, under its own label and identifier.
    fn named(label: impl Into<String>, identifier: impl Into<String>) -> Named<Self> {
        Named {
            identifier: identifier.into(),
            label: label.into(),
            marker: PhantomData,
        }
    }

    #[doc(hidden)]
    fn reference<V>(field: &str) -> FieldExpression<V> {
        FieldExpression::new(declared::<Self>().reference(field))
    }
}

/// A struct that is a stream: derive it with `#[derive(dokime::Stream)]`.
pub trait Stream: Row {
    fn stream() -> Named<Self> {
        declared()
    }

    /// Encode rows as one column per field, the form in which the host takes a window of samples.
    #[doc(hidden)]
    fn columns(rows: &[Self], buf: &mut Vec<u8>);
}

/// A struct that is a record: derive it with `#[derive(dokime::Record)]`.
pub trait Record: Row {
    fn record() -> Named<Self> {
        declared()
    }
}

/* === Implementations === */

impl<T: Row> Named<T> {
    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    /// This stream's or record's own field, as in `channel.field(Rail::voltage())`.
    ///
    /// # Panics
    ///
    /// When the expression is anything but one of `T`'s fields.
    pub fn field<V>(&self, field: FieldExpression<V>) -> FieldExpression<V> {
        let Some(declared) = T::FIELDS.iter().find(|declared| *T::reference::<V>(declared.identifier) == *field) else {
            panic!("Read a Field of {}: Pass One as {} Declares It", self.label, any::type_name::<T>());
        };
        FieldExpression::new(self.reference(declared.identifier))
    }

    fn reference(&self, field: &str) -> DataExpression {
        let source = FieldReference::new(self.identifier.as_str());
        if T::RECORD { source.record(field) } else { source.field(field) }
    }
}

impl<T: Stream> Named<T> {
    /// The library's stream under the plugin's name; views and reports never show a bare identifier.
    pub(crate) fn native(&self, plugin: &str) -> Result<plugin::Stream<T>> {
        let identifier = plugin_member(plugin, &self.identifier);
        if self.label.trim().is_empty() {
            return Err(Error::Invalid(format!("Declare Stream {identifier}: Give It a Label")));
        }
        Ok(plugin::Stream {
            description: self.label.clone(),
            ..plugin::Stream::new(identifier)
        })
    }
}

impl<T: Row> Clone for Named<T> {
    fn clone(&self) -> Self {
        T::named(self.label.as_str(), self.identifier.as_str())
    }
}

impl<T: Record> From<Named<T>> for RecordName {
    fn from(record: Named<T>) -> Self {
        Self(record.identifier)
    }
}

impl<T: Record> From<Named<T>> for RecordType {
    fn from(record: Named<T>) -> Self {
        Self {
            kind: TypeId::of::<T>(),
            name: any::type_name::<T>(),
            contract: RecordContract {
                metadata: Some(Metadata {
                    identifier: record.identifier,
                    label: record.label,
                    ..Default::default()
                }),
                message: T::name(),
                fields: fields::<T>(),
            },
            register: |registrar| registrar.register(plugin::Descriptor::<T>::new()),
        }
    }
}

impl<T: Stream> From<&Named<T>> for StreamType {
    fn from(stream: &Named<T>) -> Self {
        Self {
            identifier: stream.identifier.clone(),
            label: stream.label.clone(),
            message: T::name(),
            types: T::types(),
            fields: fields::<T>(),
            register: |registrar| registrar.register(plugin::Descriptor::<T>::new()),
        }
    }
}

impl RecordType {
    pub(crate) fn metadata(&self) -> &Metadata {
        self.contract.metadata.as_ref().expect("Record Metadata")
    }

    pub(crate) fn metadata_mut(&mut self) -> &mut Metadata {
        self.contract.metadata.as_mut().expect("Record Metadata")
    }
}

impl StreamType {
    /// The labels and units this stream adds to its message, under its name in the plugin.
    pub(crate) fn contract(self, plugin: &str) -> StreamContract {
        StreamContract {
            identifier: plugin_member(plugin, &self.identifier),
            fields: self.fields,
            ..Default::default()
        }
    }

    /// The contract of a stream only steps write, which no registered stream names or gives a message.
    pub(crate) fn written(self, plugin: &str) -> Result<StreamContract> {
        let refused = |action: &str| Error::Invalid(format!("Declare Stream {}: {action}", self.identifier));
        if self.label.trim().is_empty() {
            return Err(refused("Give It a Label"));
        }
        columns::layout(self.types.clone(), &self.message).map_err(|action| refused(&action))?;
        Ok(StreamContract {
            label: self.label.clone(),
            row: self.message.clone(),
            ..self.contract(plugin)
        })
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// A stream or record under the identifier and label its struct states, or those its name gives.
fn declared<T: Row>() -> Named<T> {
    T::named(T::LABEL.map_or_else(type_label::<T>, str::to_owned), T::IDENTIFIER.map_or_else(|| code_name::<T>(false), str::to_owned))
}

fn fields<T: Row>() -> Vec<FieldContract> {
    let contract = |field: &RowField| FieldContract {
        identifier: field.identifier.into(),
        label: field.label.into(),
        unit: field.unit.into(),
    };
    T::FIELDS.iter().map(contract).collect()
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use prost::Message;
    use prost_reflect::{DynamicMessage, ReflectMessage, Value};

    use super::{Record, RecordType, Row, Stream};
    use crate::columns::Columns;
    use crate::data_expression;

    #[derive(dokime::Stream)]
    #[dokime(identifier = "rail", label = "Output Rail")]
    struct RailReading {
        #[dokime(label = "Output Voltage", unit = "V")]
        voltage: f64,
        #[dokime(label = "Alarm")]
        alarm: Option<String>,
        #[dokime(label = "Retries")]
        retries: Option<u32>,
    }

    #[derive(dokime::Record)]
    struct LoadPoint {
        #[dokime(label = "Load", unit = "A")]
        load: f64,
    }

    #[test]
    fn a_struct_declares_its_stream_or_record_once() {
        let rail = RailReading::stream();
        assert_eq!((rail.identifier(), rail.label()), ("rail", "Output Rail"));
        let point = LoadPoint::record();
        assert_eq!((point.identifier(), point.label()), ("load_point", "Load Point"));
        let record = RecordType::from(point).contract;
        assert_eq!((record.fields[0].label.as_str(), record.fields[0].unit.as_str()), ("Load", "A"));

        // A Second Stream With the Same Fields Reads Its Own.
        let channel = RailReading::named("Channel 2", "channel_2");
        let Some(data_expression::Kind::Stream(reference)) = &channel.field(RailReading::voltage()).kind else { panic!("Stream Field") };
        assert_eq!((reference.identifier.as_str(), reference.field.as_str()), ("channel_2", "voltage"));
        assert!(matches!(LoadPoint::load().kind, Some(data_expression::Kind::Record(_))));
    }

    #[test]
    #[should_panic(expected = "Read a Field of Channel 2")]
    fn a_named_stream_refuses_another_streams_field() {
        RailReading::named("Channel 2", "channel_2").field(LoadPoint::load());
    }

    #[test]
    fn a_window_of_rows_encodes_as_the_columns_the_library_derives() {
        let rows = [
            RailReading {
                voltage: 0.0,
                alarm: None,
                retries: Some(0),
            },
            RailReading {
                voltage: 11.9,
                alarm: Some("Undervoltage".into()),
                retries: None,
            },
        ];
        let layout = Columns::<RailReading>::layout().unwrap();
        let encoded = Columns::of(&rows, 2).unwrap().encode_to_vec();
        let columns = DynamicMessage::decode(layout, encoded.as_slice()).unwrap();
        let column = |name: &str| columns.get_field_by_name(name).unwrap().as_list().unwrap().to_vec();
        assert_eq!(column("voltage"), [Value::F64(0.0), Value::F64(11.9)]);
        let values = |name: &str| {
            let element = |element: &Value| {
                let element = element.as_message().unwrap();
                let value = element.descriptor().get_field_by_name("value").unwrap();
                element.has_field(&value).then(|| element.get_field(&value).into_owned())
            };
            column(name).iter().map(element).collect::<Vec<_>>()
        };
        assert_eq!(values("alarm"), [None, Some(Value::String("Undervoltage".into()))]);
        assert_eq!(values("retries"), [Some(Value::U32(0)), None]);
        assert!(Columns::of(&rows, 3).is_err());
    }
}
