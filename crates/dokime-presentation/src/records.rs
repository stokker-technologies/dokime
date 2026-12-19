// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Decode evidence using the descriptors captured with the execution.

use dokime_protocol::{
    host::{evidence::CapturedRecord, executions::SchemasGetResponse},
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
pub fn message(r: &CapturedRecord) -> &str {
    r.message.as_deref().or_else(|| Some(r.error.as_ref()?.message.as_str())).unwrap_or_default()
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
