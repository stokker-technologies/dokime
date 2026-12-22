// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Decode evidence using the descriptors captured with the execution.

use crate::{format, quantity::Quantity};
use dokime_protocol::{
    host::{ExecutionDetail, ExecutionStep, RecordSchema, evidence::CapturedRecord, executions::SchemasGetResponse},
    model::{Metadata, Severity},
};
pub use prost_reflect::DynamicMessage;
use prost_reflect::{DescriptorPool, MessageDescriptor, ReflectMessage, SerializeOptions, Value};
use std::collections::HashMap;
use time::UtcOffset;

pub struct Schemas {
    records: HashMap<(String, u32), (RecordSchema, MessageDescriptor)>,
}
impl Schemas {
    pub fn new(pages: &[SchemasGetResponse]) -> Result<Self, String> {
        let mut pool = DescriptorPool::new();
        pool.add_file_descriptor_protos(pages.iter().flat_map(|p| p.types.iter()).flat_map(|s| s.file.iter().cloned()))
            .map_err(|e| e.to_string())?;
        let mut records = HashMap::new();
        for r in pages.iter().flat_map(|p| &p.records) {
            let descriptor = pool.get_message_by_name(r.message_name.trim_start_matches('.')).ok_or("Missing frozen message")?;
            records.insert((r.record_type.clone(), r.schema_version), (r.clone(), descriptor));
        }
        Ok(Self { records })
    }
    pub fn schema(&self, r: &CapturedRecord) -> Option<&RecordSchema> {
        self.records.get(&(r.record_type.clone(), r.schema_version)).map(|(schema, _)| schema)
    }
    pub fn decode(&self, r: &CapturedRecord) -> Result<DynamicMessage, String> {
        if r.timestamp.is_none() {
            return Err("Missing record timestamp".into());
        }
        let descriptor = if r.record_type == "dokime.log" {
            dokime_protocol::descriptor_pool().get_message_by_name("dokime.host.v1.evidence.LogsAppendRequest")
        } else {
            self.records.get(&(r.record_type.clone(), r.schema_version)).map(|(_, message)| message.clone())
        };
        DynamicMessage::decode(descriptor.ok_or("Missing frozen contract")?, r.payload.as_slice()).map_err(|e| e.to_string())
    }
}
pub fn fields(m: &DynamicMessage) -> Vec<(String, Value)> {
    m.descriptor()
        .fields()
        .filter(|f| !f.supports_presence() || m.has_field(f))
        .map(|f| (f.name().to_owned(), m.get_field(&f).into_owned()))
        .collect()
}
pub struct DisplayRecord {
    pub title: String,
    pub message: String,
    pub summary: String,
    pub fields: Vec<(String, String)>,
}

fn visible(name: &str) -> bool {
    !matches!(name, "identifier" | "id" | "scope" | "execution" | "record_type") && !name.ends_with("_id") && !name.ends_with("_ids")
}

fn is_timestamp(m: &DynamicMessage) -> bool {
    m.descriptor().full_name() == "google.protobuf.Timestamp"
}

/// A value as text; `exact` keeps every digit of a float, as a copy has it.
fn display_value(value: &Value, offset: UtcOffset, exact: bool) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::F64(n) if exact || !n.is_finite() => format::shortest(n),
        Value::F32(n) if exact || !n.is_finite() => format::shortest(n),
        Value::F64(n) => format::number(*n, None, None),
        Value::F32(n) => format::number(f64::from(*n), None, None),
        Value::Bytes(b) => crate::artifacts::size(b.len() as u64),
        Value::Message(m) if is_timestamp(m) => {
            let time = m.transcode_to::<prost_types::Timestamp>().unwrap_or_default();
            format::timestamp(&time, None, None, None, offset)
        }
        Value::Message(m) => fields(m)
            .into_iter()
            .filter(|(key, _)| visible(key))
            .map(|(key, v)| {
                let (label, unit) = format::field(&key, "");
                format!("{label} {}", Quantity::new(display_value(&v, offset, exact), &unit))
            })
            .collect::<Vec<_>>()
            .join(" · "),
        Value::List(items) => items.iter().map(|v| display_value(v, offset, exact)).collect::<Vec<_>>().join(", "),
        Value::Map(items) => {
            let mut lines = items
                .iter()
                .map(|(key, v)| format!("{} {}", display_value(&key.clone().into(), offset, exact), display_value(v, offset, exact)))
                .collect::<Vec<_>>();
            lines.sort();
            lines.join(" · ")
        }
        _ => value.to_string(),
    }
}

pub(crate) fn field(name: &str, meta: Option<&Metadata>) -> (String, String) {
    let unit = meta.and_then(|f| f.attributes.get("unit")).map(|v| format::value(v, None)).unwrap_or_default();
    let (derived, unit) = format::field(name, &unit);
    let label = meta.map(|f| &f.label).filter(|s| !s.is_empty() && *s != name).cloned().unwrap_or(derived);
    (label, unit)
}

/// The payload's fields worth showing, in the schema's order: no identifiers, and nothing the
/// record already says itself.
fn shown<'a>(
    r: &CapturedRecord, schema: Option<&'a RecordSchema>, mut values: Vec<(String, Value)>,
) -> Vec<(String, Option<&'a Metadata>, Value)> {
    let message = message(r);
    let metadata = schema.into_iter().flat_map(|s| &s.fields).filter_map(|f| f.metadata.as_ref()).collect::<Vec<_>>();
    values.sort_by_key(|(name, _)| metadata.iter().position(|f| f.identifier == *name).unwrap_or(usize::MAX));
    values
        .into_iter()
        .filter(|(name, value)| {
            visible(name)
                && !(matches!(name.as_str(), "timestamp" | "received_at" | "at") && !matches!(value, Value::Message(_)))
                && !(name == "message" && matches!(value, Value::String(s) if s == message))
                && !(name == "severity" && r.record_type == "dokime.log")
                && !matches!(value, Value::Message(t) if is_timestamp(t) && t.transcode_to::<prost_types::Timestamp>().ok() == r.timestamp)
        })
        .map(|(name, value)| {
            let meta = metadata.iter().find(|f| f.identifier == name).copied();
            (name, meta, value)
        })
        .collect()
}

pub fn display(r: &CapturedRecord, schema: Option<&RecordSchema>, values: Vec<(String, Value)>, offset: UtcOffset) -> DisplayRecord {
    let title = schema
        .and_then(|s| s.metadata.as_ref())
        .map(|m| &m.label)
        .filter(|s| !s.is_empty() && **s != r.record_type)
        .cloned()
        .unwrap_or_else(|| format::title(r.record_type.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or("Record")));
    let message = message(r).to_owned();
    let mut rows = Vec::new();
    for (name, meta, value) in shown(r, schema, values) {
        let (label, unit) = field(&name, meta);
        rows.push((label, Quantity::new(display_value(&value, offset, false), &unit).to_string()));
    }
    if let Some(v) = &r.details {
        rows.push(("Details".into(), format::value(v, None)));
    }
    let summary = if message.is_empty() {
        rows.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(" · ")
    } else {
        message.clone()
    };
    DisplayRecord { title, message, summary, fields: rows }
}

/// A record with the schema its execution froze and its decoded payload, if it could be decoded.
pub struct Decoded<'a> {
    pub record: &'a CapturedRecord,
    pub schema: Option<&'a RecordSchema>,
    pub payload: Option<&'a DynamicMessage>,
}

/// Where a record stands in its execution.
pub struct Place<'a> {
    /// The record of the same type just before it.
    pub previous: Option<Decoded<'a>>,
    /// Its number among the records of its type, counted from one, and how many there are.
    pub number: usize,
    pub count: usize,
    pub execution: Option<&'a ExecutionDetail>,
    pub steps: &'a [ExecutionStep],
    pub offset: UtcOffset,
}

/// Everything known about one record, as the app and the report show it.
pub struct Details {
    pub description: String,
    pub message: String,
    /// When and where it was recorded, as label and value.
    pub context: Vec<(&'static str, Quantity)>,
    pub fields: Vec<DetailField>,
    /// Whether an earlier record of its type was there to compare with.
    pub compared: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct DetailField {
    pub label: String,
    pub description: String,
    pub value: Quantity,
    pub previous: Quantity,
    /// What changed since the previous record: a signed difference for numbers, otherwise a word.
    /// Empty when nothing did.
    pub change: Quantity,
}

/// One value of a payload. Nested messages are taken apart, so every value has a row of its own.
struct Leaf {
    path: String,
    label: String,
    description: String,
    unit: String,
    value: Value,
}

fn leaves(path: &str, prefix: &str, name: &str, meta: Option<&Metadata>, value: Value, out: &mut Vec<Leaf>) {
    let (label, unit) = field(name, meta);
    let path = format!("{path}/{name}");
    let label = if prefix.is_empty() { label } else { format!("{prefix} · {label}") };
    match value {
        Value::Message(m) if !is_timestamp(&m) => {
            for (name, value) in fields(&m).into_iter().filter(|(name, _)| visible(name)) {
                leaves(&path, &label, &name, None, value, out);
            }
        }
        value => out.push(Leaf {
            path,
            label,
            description: meta.map(|m| m.description.clone()).unwrap_or_default(),
            unit,
            value,
        }),
    }
}

impl Decoded<'_> {
    fn leaves(&self) -> Vec<Leaf> {
        let mut out = Vec::new();
        for (name, meta, value) in shown(self.record, self.schema, self.payload.map(fields).unwrap_or_default()) {
            leaves("", "", &name, meta, value, &mut out);
        }
        out
    }
}

fn change(old: &Value, new: &Value, unit: &str) -> Quantity {
    let integer = |v: &Value| {
        let signed = v.as_i64().or(v.as_i32().map(i64::from)).map(i128::from);
        signed.or(v.as_u64().or(v.as_u32().map(u64::from)).map(i128::from))
    };
    let float = |v: &Value| v.as_f64().or(v.as_f32().map(f64::from));
    if old == new {
        return Quantity::default();
    }
    if let Some((old, new)) = integer(old).zip(integer(new)) {
        return Quantity::new(format!("{:+}", new - old), unit);
    }
    match float(old).zip(float(new)) {
        Some((old, new)) if old.is_nan() && new.is_nan() => Quantity::default(),
        Some((old, new)) if (new - old).is_finite() => {
            let sign = if new > old { "+" } else { "" };
            let text = format!("{sign}{}", format::number(new - old, None, None));
            Quantity::rounded(text, format!("{sign}{}", format::full(new - old)), unit)
        }
        _ => "Changed".into(),
    }
}

fn elapsed(from: Option<&prost_types::Timestamp>, to: Option<&prost_types::Timestamp>) -> Option<Quantity> {
    let (from, to) = (from?, to?);
    // Subtract Whole Seconds First: Epoch Seconds With Nanoseconds Do Not Fit a Double.
    Quantity::duration((to.seconds - from.seconds) as f64 + f64::from(to.nanos - from.nanos) * 1e-9)
}

pub fn details(source: &Decoded<'_>, place: &Place<'_>) -> Details {
    let r = source.record;
    let at = r.timestamp.as_ref();
    let step_id = r.scope.as_ref().and_then(|s| s.step_id.as_ref()).filter(|id| !id.is_empty());
    let step = step_id.and_then(|id| place.steps.iter().find(|s| s.step_id == *id));
    let label = |m: &Option<Metadata>| m.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty());
    let test = place.execution.map(|e| [label(&e.admitted_suite), label(&e.admitted_template)].into_iter().flatten().collect::<Vec<_>>());
    let context = [
        ("Time", at.map(|t| format!("{}.{:03}", format::timestamp(t, None, None, None, place.offset), t.nanos / 1_000_000).into())),
        ("Since Start", elapsed(place.execution.and_then(|e| e.started_at.as_ref()), at)),
        (
            "Step",
            step.map(|s| {
                format!("{} ({} of {})", label(&s.metadata).unwrap_or_else(|| "Step".into()), s.ordinal + 1, place.steps.len()).into()
            }),
        ),
        ("Since Step Start", step.and_then(|s| elapsed(s.started_at.as_ref(), at))),
        ("Of This Type", Some(format!("{} of {}", place.number, place.count).into())),
        ("Since Previous", place.previous.as_ref().and_then(|p| elapsed(p.record.timestamp.as_ref(), at))),
        // Most records are received the moment they are taken; only a delay says something.
        ("Received After", elapsed(at, r.received_at.as_ref()).filter(|t| *t != Quantity::new("0", "s"))),
        ("Test", test.map(|t| t.join(" · ").into()).filter(|s: &Quantity| !s.is_empty())),
    ];
    let previous = place.previous.as_ref().filter(|p| p.payload.is_some());
    let mut old = previous.map(Decoded::leaves).unwrap_or_default();
    let text = |leaf: &Leaf| {
        let [shown, full] = [false, true].map(|exact| display_value(&leaf.value, place.offset, exact));
        Quantity::rounded(shown, full, &leaf.unit)
    };
    let mut fields = Vec::new();
    for leaf in source.leaves() {
        let before = old.iter().position(|o| o.path == leaf.path).map(|i| old.remove(i));
        fields.push(DetailField {
            value: text(&leaf),
            previous: before.as_ref().map(text).unwrap_or_default(),
            change: match &before {
                Some(before) => change(&before.value, &leaf.value, &leaf.unit),
                None if previous.is_some() => "Added".into(),
                None => Quantity::default(),
            },
            label: leaf.label,
            description: leaf.description,
        });
    }
    if source.payload.is_none() {
        fields.push(DetailField {
            label: "Fields".into(),
            value: "Record Could Not Be Decoded".into(),
            ..Default::default()
        });
    } else {
        fields.extend(old.into_iter().map(|leaf| DetailField {
            previous: text(&leaf),
            change: "Removed".into(),
            label: leaf.label,
            description: leaf.description,
            ..Default::default()
        }));
    }
    Details {
        description: source.schema.and_then(|s| s.metadata.as_ref()).map(|m| m.description.clone()).unwrap_or_default(),
        message: message(r).to_owned(),
        context: context.into_iter().filter_map(|(label, value)| Some((label, value?))).collect(),
        fields,
        compared: previous.is_some(),
    }
}

/// The whole record as JSON, with its fields named and typed as its plugin declared them.
pub fn json(source: &Decoded<'_>) -> String {
    let r = source.record;
    let options = SerializeOptions::new().use_proto_field_name(true).skip_default_fields(false).stringify_64_bit_integers(false);
    let fields = source.payload.and_then(|m| m.serialize_with_options(serde_json::value::Serializer, &options).ok());
    let time = |t: &Option<prost_types::Timestamp>| t.as_ref().map(ToString::to_string);
    let value = serde_json::json!({
        "id": r.record_id,
        "type": r.record_type,
        "level": level(r),
        "time": time(&r.timestamp),
        "received_at": time(&r.received_at),
        "source": r.source,
        "step": r.scope.as_ref().and_then(|s| s.step_id.as_ref()),
        "message": r.message,
        "fields": fields,
    });
    format!("{value:#}")
}

pub fn message(r: &CapturedRecord) -> &str {
    r.message.as_deref().filter(|s| !s.trim().is_empty()).or_else(|| Some(r.error.as_ref()?.message.as_str())).unwrap_or_default()
}
pub fn reaches(r: &CapturedRecord, threshold: Severity) -> bool {
    let severity = match r.severity() {
        Severity::Unspecified => Severity::Info,
        level => level,
    };
    severity >= threshold
}
pub fn level(r: &CapturedRecord) -> &'static str {
    match r.severity() {
        Severity::Failure => "Error",
        Severity::Warning => "Warning",
        Severity::Debug => "Debug",
        _ => "Info",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet, field_descriptor_proto::Type};
    #[test]
    fn summary_uses_schema_order_and_skips_identifiers() {
        use dokime_protocol::{
            host::SchemaField,
            model::{Metadata, value::Kind},
        };
        let mut distance = Metadata {
            identifier: "range".into(),
            label: "Distance".into(),
            ..Default::default()
        };
        distance.attributes.insert("unit".into(), dokime_protocol::model::Value { kind: Some(Kind::Text("m".into())) });
        let schema = RecordSchema {
            fields: vec![SchemaField {
                metadata: Some(distance),
                ..Default::default()
            }],
            ..Default::default()
        };
        let fields = vec![
            ("connected".into(), Value::Bool(true)),
            ("range".into(), Value::F64(48.6)),
            ("link_id".into(), Value::String("internal".into())),
        ];
        let mut record = CapturedRecord::default();
        assert_eq!(display(&record, Some(&schema), fields.clone(), UtcOffset::UTC).summary, "Distance 48.60 m · Connected Yes");
        record.message = Some("Ready".into());
        assert_eq!(display(&record, Some(&schema), fields, UtcOffset::UTC).summary, "Ready");
    }

    #[test]
    fn frozen_version_preserves_unsigned_values() {
        let field = FieldDescriptorProto {
            name: Some("reading".into()),
            number: Some(1),
            r#type: Some(Type::Uint64 as i32),
            ..Default::default()
        };
        let message = DescriptorProto {
            name: Some("Reading".into()),
            field: vec![field],
            ..Default::default()
        };
        let file = FileDescriptorProto {
            name: Some("reading.proto".into()),
            syntax: Some("proto3".into()),
            message_type: vec![message],
            ..Default::default()
        };
        let schema = dokime_protocol::host::RecordSchema {
            record_type: "sample".into(),
            schema_version: 2,
            message_name: "Reading".into(),
            ..Default::default()
        };
        let schemas = Schemas::new(&[SchemasGetResponse {
            types: Some(FileDescriptorSet { file: vec![file] }),
            records: vec![schema],
            ..Default::default()
        }])
        .unwrap();
        let mut record = CapturedRecord {
            record_type: "sample".into(),
            schema_version: 2,
            timestamp: Some(Default::default()),
            payload: vec![8, 255, 255, 255, 255, 255, 255, 255, 255, 255, 1],
            ..Default::default()
        };
        assert_eq!(fields(&schemas.decode(&record).unwrap())[0].1, Value::U64(u64::MAX));
        record.schema_version = 1;
        assert!(schemas.decode(&record).is_err())
    }

    #[test]
    fn details_place_a_record_and_compare_it_with_the_previous_one() {
        use dokime_protocol::model::EvidenceScope;
        let field = |name: &str, number, kind: Type, nested: Option<&str>| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number),
            r#type: Some(kind as i32),
            type_name: nested.map(Into::into),
            ..Default::default()
        };
        let message = |name: &str, field| DescriptorProto {
            name: Some(name.into()),
            field,
            ..Default::default()
        };
        let file = FileDescriptorProto {
            name: Some("link.proto".into()),
            syntax: Some("proto3".into()),
            message_type: vec![
                message(
                    "Link",
                    vec![
                        field("lines", 1, Type::Uint64, None),
                        field("state", 2, Type::String, None),
                        field("port", 3, Type::Message, Some(".Port")),
                    ],
                ),
                message("Port", vec![field("speed", 1, Type::Uint32, None)]),
            ],
            ..Default::default()
        };
        let mut lines = Metadata::new("lines", "Lines");
        lines.description = "Lines Read So Far".into();
        let schema = RecordSchema {
            record_type: "link".into(),
            schema_version: 1,
            message_name: "Link".into(),
            fields: vec![dokime_protocol::host::SchemaField {
                metadata: Some(lines),
                ..Default::default()
            }],
            ..Default::default()
        };
        let schemas = Schemas::new(&[SchemasGetResponse {
            types: Some(FileDescriptorSet { file: vec![file] }),
            records: vec![schema.clone()],
            ..Default::default()
        }])
        .unwrap();
        let at = |seconds, nanos| Some(prost_types::Timestamp { seconds, nanos });
        let record = |seconds, payload: &[u8]| CapturedRecord {
            record_type: "link".into(),
            schema_version: 1,
            timestamp: at(seconds, 5_000_000),
            received_at: at(seconds, 8_000_000),
            payload: payload.into(),
            scope: Some(EvidenceScope {
                step_id: Some("search".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        // Lines 40, State "idle", Port Speed 7; then Lines 67, State "up" and No Port.
        let (before, now) = (record(100, b"\x08\x28\x12\x04idle\x1a\x02\x08\x07"), record(102, b"\x08\x43\x12\x02up"));
        let (old, new) = (schemas.decode(&before).unwrap(), schemas.decode(&now).unwrap());
        let source = Decoded {
            record: &now,
            schema: Some(&schema),
            payload: Some(&new),
        };
        let steps = [ExecutionStep {
            step_id: "search".into(),
            metadata: Some(Metadata::new("search", "Search Link")),
            started_at: at(101, 5_000_000),
            ..Default::default()
        }];
        let execution = ExecutionDetail {
            started_at: at(42, 5_000_000),
            ..Default::default()
        };
        let details = details(
            &source,
            &Place {
                previous: Some(Decoded {
                    record: &before,
                    schema: Some(&schema),
                    payload: Some(&old),
                }),
                number: 2,
                count: 3,
                execution: Some(&execution),
                steps: &steps,
                offset: UtcOffset::UTC,
            },
        );
        let context: Vec<_> = details.context.iter().map(|(k, v)| (*k, v.to_string())).collect();
        assert_eq!(
            context,
            [
                ("Time", "1970-01-01 00:01:42.005"),
                ("Since Start", "1 min"),
                ("Step", "Search Link (1 of 1)"),
                ("Since Step Start", "1 s"),
                ("Of This Type", "2 of 3"),
                ("Since Previous", "2 s"),
                ("Received After", "3 ms"),
            ]
            .map(|(label, value)| (label, value.to_owned()))
        );
        let rows: Vec<_> =
            details.fields.iter().map(|f| [f.label.clone(), f.value.to_string(), f.previous.to_string(), f.change.to_string()]).collect();
        assert_eq!(
            rows,
            [["Lines", "67", "40", "+27"], ["State", "up", "idle", "Changed"], ["Port · Speed", "", "7", "Removed"]]
                .map(|row| row.map(str::to_owned))
        );
        assert_eq!(details.fields[0].description, "Lines Read So Far");
        let json: serde_json::Value = serde_json::from_str(&json(&source)).unwrap();
        assert_eq!(json["fields"]["lines"], 67);
        // Copies Are in Full, and Whole Numbers Subtract Without Rounding.
        assert_eq!(display_value(&Value::F64(868_100_000.), UtcOffset::UTC, true), "868100000");
        assert_eq!(display_value(&Value::F32(48.123_455), UtcOffset::UTC, true), "48.123455");
        assert_eq!(display_value(&Value::F32(48.123_455), UtcOffset::UTC, false), "48.12");
        assert_eq!(change(&Value::U64(u64::MAX - 1), &Value::U64(u64::MAX), "").to_string(), "+1");
        assert_eq!(change(&Value::F64(f64::NAN), &Value::F64(f64::NAN), ""), Quantity::default());
        assert_eq!(json["time"], "1970-01-01T00:01:42.005Z");
    }
}
