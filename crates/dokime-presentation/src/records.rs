// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Decode evidence using the descriptors captured with the execution.

use crate::format;
use dokime_protocol::{
    host::{RecordSchema, evidence::CapturedRecord, executions::SchemasGetResponse},
    model::Severity,
};
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor, ReflectMessage, Value};
use std::collections::HashMap;

pub struct Schemas {
    messages: HashMap<(String, u32), MessageDescriptor>,
}
impl Schemas {
    pub fn new(pages: &[SchemasGetResponse]) -> Result<Self, String> {
        let mut pool = DescriptorPool::new();
        pool.add_file_descriptor_protos(pages.iter().flat_map(|p| p.types.iter()).flat_map(|s| s.file.iter().cloned()))
            .map_err(|e| e.to_string())?;
        let mut messages = HashMap::new();
        for r in pages.iter().flat_map(|p| &p.records) {
            let descriptor = pool.get_message_by_name(r.message_name.trim_start_matches('.')).ok_or("Missing frozen message")?;
            messages.insert((r.record_type.clone(), r.schema_version), descriptor);
        }
        Ok(Self { messages })
    }
    pub fn decode(&self, r: &CapturedRecord) -> Result<DynamicMessage, String> {
        if r.timestamp.is_none() {
            return Err("Missing record timestamp".into());
        }
        let descriptor = if r.record_type == "dokime.log" {
            dokime_protocol::descriptor_pool().get_message_by_name("dokime.host.v1.evidence.LogsAppendRequest")
        } else {
            self.messages.get(&(r.record_type.clone(), r.schema_version)).cloned()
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

fn display_value(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.into(),
        Value::F64(n) => format::number(*n, None, None),
        Value::F32(n) => format::number(f64::from(*n), None, None),
        Value::Bytes(b) => crate::artifacts::size(b.len() as u64),
        Value::Message(m) if m.descriptor().full_name() == "google.protobuf.Timestamp" => {
            let time = m.transcode_to::<prost_types::Timestamp>().unwrap_or_default();
            format::timestamp(&time, None, None, None, time::UtcOffset::UTC)
        }
        Value::Message(m) => fields(m)
            .into_iter()
            .filter(|(key, _)| visible(key))
            .map(|(key, v)| {
                let (label, unit) = format::field(&key, "");
                format!("{} {}", format::unit(&label, &unit), display_value(&v))
            })
            .collect::<Vec<_>>()
            .join(" · "),
        Value::List(items) => items.iter().map(display_value).collect::<Vec<_>>().join(", "),
        Value::Map(items) => {
            let mut lines =
                items.iter().map(|(key, v)| format!("{} {}", display_value(&key.clone().into()), display_value(v))).collect::<Vec<_>>();
            lines.sort();
            lines.join(" · ")
        }
        _ => value.to_string(),
    }
}

pub(crate) fn field(name: &str, meta: Option<&dokime_protocol::model::Metadata>) -> (String, String) {
    let unit = meta.and_then(|f| f.attributes.get("unit")).map(|v| format::value(v, None)).unwrap_or_default();
    let (derived, unit) = format::field(name, &unit);
    let label = meta.map(|f| &f.label).filter(|s| !s.is_empty() && *s != name).cloned().unwrap_or(derived);
    (label, unit)
}

pub fn display(r: &CapturedRecord, schema: Option<&RecordSchema>, mut values: Vec<(String, Value)>) -> DisplayRecord {
    let title = schema
        .and_then(|s| s.metadata.as_ref())
        .map(|m| &m.label)
        .filter(|s| !s.is_empty() && **s != r.record_type)
        .cloned()
        .unwrap_or_else(|| format::title(r.record_type.rsplit('.').next().filter(|s| !s.is_empty()).unwrap_or("Record")));
    let message = message(r).to_owned();
    let mut rows = Vec::new();
    let metadata = schema.into_iter().flat_map(|s| &s.fields).filter_map(|f| f.metadata.as_ref()).collect::<Vec<_>>();
    values.sort_by_key(|(name, _)| metadata.iter().position(|f| f.identifier == *name).unwrap_or(usize::MAX));
    for (name, value) in values {
        if !visible(&name)
            || (matches!(name.as_str(), "timestamp" | "received_at" | "at") && !matches!(value, Value::Message(_)))
            || (name == "message" && matches!(&value, Value::String(s) if s == &message))
            || (name == "severity" && r.record_type == "dokime.log")
            || matches!(&value, Value::Message(t) if t.descriptor().full_name()=="google.protobuf.Timestamp" && t.transcode_to::<prost_types::Timestamp>().ok()==r.timestamp)
        {
            continue;
        }
        let meta = metadata.iter().find(|f| f.identifier == name);
        let (label, unit) = field(&name, meta.copied());
        let mut text = display_value(&value);
        if !unit.is_empty() {
            text.push(' ');
            text.push_str(&unit);
        }
        rows.push((label, text));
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
        assert_eq!(display(&record, Some(&schema), fields.clone()).summary, "Distance 48.6 m · Connected Yes");
        record.message = Some("Ready".into());
        assert_eq!(display(&record, Some(&schema), fields).summary, "Ready");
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
}
