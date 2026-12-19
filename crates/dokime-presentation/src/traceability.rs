// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Keep authored sections distinct and merge inferred groups by their display title.

use crate::format;
use dokime_protocol::{
    host::evidence::TraceabilitySnapshot,
    model::{TraceabilityEntry, value::Kind},
};
use std::collections::HashMap;

pub struct Group<'a> {
    pub title: &'a str,
    pub rows: Vec<Row<'a>>,
}
pub struct Row<'a> {
    pub entry: &'a TraceabilityEntry,
    pub label: String,
    pub text: String,
}

fn inferred(s: &TraceabilitySnapshot, e: &TraceabilityEntry) -> &'static str {
    let source = e.source.strip_prefix("traceability.").unwrap_or_default().split('.').next();
    match source {
        Some("test_definition") => return "Test Definition",
        Some("test_execution") => return "Test Execution",
        Some("leases") => return "Leases",
        Some("host") => return "Host",
        _ => (),
    }
    let mut text = e.source.clone();
    if let Some(m) = &e.metadata {
        text += &format!(" {} {}", m.identifier, m.label)
    }
    text.make_ascii_lowercase();
    for (words, title) in [
        ("traceability.python_interfaces", "Python Interfaces"),
        ("traceability.head_unit", "Head Unit Traceability"),
        ("bluetooth", "Bluetooth Traceability"),
        ("wifi", "WiFi Traceability"),
        ("network", "Network Traceability"),
        ("host", "Host Traceability"),
        ("power battery", "Power Traceability"),
        ("environment weather location", "Environment Traceability"),
        ("cycle suite", "Cycle Traceability"),
        ("execution", "Execution Traceability"),
        ("instrument device dut", "Head Unit Traceability"),
    ] {
        if words.split_whitespace().any(|w| text.contains(w)) {
            return title;
        }
    }
    match &s.scope {
        Some(s) if s.execution_id.is_some() => "Execution Traceability",
        Some(s) if s.case_id.is_some() => "Case Traceability",
        Some(s) if s.cycle_id.is_some() => "Cycle Traceability",
        _ => "Runtime Traceability",
    }
}
pub fn groups(snapshots: &[TraceabilitySnapshot]) -> Vec<Group<'_>> {
    let mut groups = Vec::new();
    let mut positions = HashMap::new();
    let mut rows = HashMap::new();
    for s in snapshots {
        for entry in &s.entries {
            if entry.source == "traceability.environment" {
                continue;
            }
            let Some(meta) = &entry.metadata else { continue };
            let (title, key) = match &s.metadata {
                Some(m) => (m.label.as_str(), format!("{}:{}", s.traceability_id, m.identifier)),
                None => {
                    let title = inferred(s, entry);
                    (title, title.into())
                }
            };
            let index = *positions.entry(key).or_insert_with(|| {
                groups.push(Group { title, rows: vec![] });
                groups.len() - 1
            });
            let items = &mut groups[index].rows;
            let row = Row {
                entry,
                label: format::unit(&meta.label, &entry.unit),
                text: entry.value.as_ref().map_or_else(|| "-".into(), |v| format::value(v, None)),
            };
            if s.metadata.is_some() {
                items.push(row);
                continue;
            }
            match entry.value.as_ref().and_then(|v| v.kind.as_ref()) {
                None | Some(Kind::Null(_)) => continue,
                Some(Kind::Text(v)) if v.is_empty() => continue,
                Some(Kind::List(v)) if v.values.is_empty() => continue,
                _ => (),
            }
            let id = meta.identifier.to_ascii_lowercase();
            let label = meta.label.to_ascii_lowercase().replace(' ', "_");
            let mut key = id.as_str();
            if id.starts_with("resource.") {
                key = id.splitn(4, '.').nth(3).unwrap_or(key)
            }
            if id.starts_with("traceability.") {
                key = id.splitn(3, '.').nth(2).unwrap_or(key)
            }
            let mut score = if id.contains(".head_unit.") {
                5
            } else if id.contains(".traceability.") {
                3
            } else if id.contains(".device_info.") {
                -4
            } else {
                0
            };
            if title == "Head Unit Traceability" {
                if [".reads", ".captured_at", ".tool_properties", ".properties", ".identity"].iter().any(|x| id.ends_with(x)) {
                    continue;
                }
                for field in
                    ["instrument_serial_number", "serial_number", "firmware_version", "production_number", "model_number", "tool_type"]
                {
                    if id.contains(field) || label.contains(field) || (field == "firmware_version" && label.contains("firmware")) {
                        key = field;
                        break;
                    }
                }
                if label.contains("serial") || label.contains("firmware") {
                    score += 8
                }
            }
            let (pos, best) = rows.entry((index, key.to_owned())).or_insert((items.len(), score));
            if *pos == items.len() {
                items.push(row)
            } else if score > *best {
                items[*pos] = row;
                *best = score
            }
        }
    }
    groups.retain(|g| !g.rows.is_empty());
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{Metadata, Value};
    #[test]
    fn authored_sections_keep_their_identity() {
        let mut snapshots = ["a", "b"].map(|id| TraceabilitySnapshot {
            traceability_id: id.into(),
            metadata: Some(Metadata {
                label: "Device".into(),
                identifier: "device".into(),
                ..Default::default()
            }),
            entries: vec![TraceabilityEntry {
                metadata: Some(Metadata {
                    identifier: "clock".into(),
                    label: "Clock".into(),
                    ..Default::default()
                }),
                source: "traceability.host.cpu".into(),
                unit: "Hz".into(),
                value: Some(Value { kind: Some(Kind::Integer(10)) }),
            }],
            ..Default::default()
        });
        let stated = groups(&snapshots);
        assert_eq!(stated.len(), 2);
        assert_eq!(stated[0].rows[0].label, "Clock [Hz]");
        for s in &mut snapshots {
            s.metadata = None
        }
        let inferred = groups(&snapshots);
        assert_eq!(inferred.len(), 1);
        assert_eq!(inferred[0].title, "Host");
        assert_eq!(inferred[0].rows.len(), 1);
    }
}
