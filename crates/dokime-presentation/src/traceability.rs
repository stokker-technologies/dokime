// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Group traceability by the section its author filed each entry under.

use crate::format;
use dokime_protocol::{
    host::evidence::TraceabilitySnapshot,
    model::{TraceabilityEntry, value::Kind},
};
use std::collections::HashMap;

/// Entries filed under no section share this heading.
pub const UNTITLED: &str = "Traceability";

pub struct Group<'a> {
    pub title: &'a str,
    pub rows: Vec<Row<'a>>,
}
pub struct Row<'a> {
    pub entry: &'a TraceabilityEntry,
    pub label: String,
    /// The unit symbol, shown muted beside the label.
    pub unit: String,
    pub text: String,
}

fn empty(entry: &TraceabilityEntry) -> bool {
    match entry.value.as_ref().and_then(|v| v.kind.as_ref()) {
        None | Some(Kind::Null(_)) => true,
        Some(Kind::Text(v)) => v.is_empty(),
        Some(Kind::List(v)) => v.values.is_empty(),
        _ => false,
    }
}

/// Groups in first-seen order. A template's stated snapshot is its own group (two templates may
/// both say "Device Under Test" and mean two devices); other entries go under their section.
/// Snapshots arrive oldest first: an execution's latest revision of an entry wins and keeps the
/// entry's place, an entry cleared to an empty value drops out, and executions that agree on an
/// entry show it once.
pub fn groups(snapshots: &[TraceabilitySnapshot]) -> Vec<Group<'_>> {
    let mut latest: Vec<Option<(String, &str, &TraceabilityEntry)>> = vec![];
    let mut slots: HashMap<(String, String, String), usize> = HashMap::new();
    for s in snapshots {
        let execution = s.scope.as_ref().and_then(|scope| scope.execution_id.clone()).unwrap_or_default();
        for entry in &s.entries {
            let Some(meta) = &entry.metadata else { continue };
            let (group, title) = match &s.metadata {
                Some(m) => (format!("stated:{}:{}", s.traceability_id, m.identifier), m.label.as_str()),
                None => {
                    let title = if entry.section.is_empty() { UNTITLED } else { entry.section.as_str() };
                    (format!("section:{title}"), title)
                }
            };
            let key = (execution.clone(), group.clone(), meta.identifier.clone());
            let slot = *slots.entry(key).or_insert_with(|| {
                latest.push(None);
                latest.len() - 1
            });
            latest[slot] = (!empty(entry)).then_some((group, title, entry));
        }
    }
    let mut groups: Vec<Group<'_>> = vec![];
    let mut positions: HashMap<String, usize> = HashMap::new();
    for (group, title, entry) in latest.into_iter().flatten() {
        let index = *positions.entry(group).or_insert_with(|| {
            groups.push(Group { title, rows: vec![] });
            groups.len() - 1
        });
        let rows = &mut groups[index].rows;
        let identifier = entry.metadata.as_ref().map(|m| m.identifier.as_str());
        if rows.iter().any(|r| r.entry.metadata.as_ref().map(|m| m.identifier.as_str()) == identifier && r.entry.value == entry.value) {
            continue;
        }
        let meta = entry.metadata.as_ref().expect("filtered above");
        rows.push(Row {
            entry,
            label: if meta.label.is_empty() { meta.identifier.clone() } else { meta.label.clone() },
            unit: format::symbol(&entry.unit),
            text: entry.value.as_ref().map_or_else(|| "-".into(), |v| format::value(v, None)),
        });
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use dokime_protocol::model::{Metadata, Value};
    fn entry(id: &str, section: &str, value: i64) -> TraceabilityEntry {
        TraceabilityEntry {
            metadata: Some(Metadata {
                identifier: id.into(),
                label: "Clock".into(),
                ..Default::default()
            }),
            source: "traceability.host.cpu".into(),
            unit: "Hz".into(),
            value: Some(Value { kind: Some(Kind::Integer(value)) }),
            section: section.into(),
        }
    }
    #[test]
    fn authored_sections_keep_their_identity() {
        let mut snapshots = ["a", "b"].map(|id| TraceabilitySnapshot {
            traceability_id: id.into(),
            metadata: Some(Metadata {
                label: "Device".into(),
                identifier: "device".into(),
                ..Default::default()
            }),
            entries: vec![entry("clock", "Host", 10)],
            ..Default::default()
        });
        let stated = groups(&snapshots);
        assert_eq!(stated.len(), 2);
        assert_eq!((stated[0].rows[0].label.as_str(), stated[0].rows[0].unit.as_str()), ("Clock", "Hz"));
        for s in &mut snapshots {
            s.metadata = None
        }
        let filed = groups(&snapshots);
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[0].title, "Host");
        assert_eq!(filed[0].rows.len(), 1);
    }
    #[test]
    fn the_latest_revision_wins_and_unfiled_entries_share_a_section() {
        let snapshots =
            [entry("clock", "", 1), entry("clock", "", 2)].map(|e| TraceabilitySnapshot { entries: vec![e], ..Default::default() });
        let groups = groups(&snapshots);
        assert_eq!(groups[0].title, UNTITLED);
        assert_eq!(groups[0].rows.len(), 1);
        assert_eq!(groups[0].rows[0].text, "2");
    }
}
