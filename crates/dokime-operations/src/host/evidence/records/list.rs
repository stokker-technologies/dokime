/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Evidence Records List

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;

// Third Party Imports
use harmos_protocol::model::ReadCut;
use prost::Message;
use prost_reflect::Kind;
use sha2::{Digest, Sha256};

// Local Imports
use crate::{
    Error, Result,
    host::{ClientSettings, Context},
};
use dokime_protocol::host::evidence::CapturedRecord;
use dokime_protocol::host::evidence::RecordsListRequest;
use dokime_protocol::host::evidence::RecordsListResponse;
use dokime_protocol::host::evidence::record_scope;
use dokime_protocol::host::{Field, FieldType, Schema};
use dokime_protocol::model::{EvidenceScope, RecordContracts};
use dokime_storage::{Evidence, EvidenceOwner, ExecutionCut, Store};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Records/List";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: RecordsListRequest) -> Result<RecordsListResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async { read_page(context, request, None) }).await
}

/// One Page at a Cut; a Watch Passes the Cut It Sent Last, So Its Page Holds Only Later Records.
pub(crate) fn read_page(context: &Context, request: RecordsListRequest, after: Option<&ReadCut>) -> Result<RecordsListResponse> {
    let selection = request.selection.clone().unwrap_or_default();
    crate::host::evidence::selection::validate(&selection)?;
    let mut scope = selection.scope.clone().unwrap_or_default();
    if let Some(selected) = request.scope.as_ref().and_then(|scope| scope.kind.as_ref()) {
        match selected {
            record_scope::Kind::Execution(id) => {
                if scope.execution_id.as_ref().is_some_and(|value| value != id) {
                    return Err(Error::Invalid("List Records: Keep Both Scope Selections Consistent".into()));
                }
                scope.execution_id = Some(id.clone());
            }
            record_scope::Kind::Cycle(cycle) => {
                if let Some(execution) = &cycle.execution_id {
                    if scope.execution_id.as_ref().is_some_and(|value| value != execution) {
                        return Err(Error::Invalid("List Records: Keep Both Execution Selections Consistent".into()));
                    }
                    scope.execution_id = Some(execution.clone());
                }
                if scope.cycle_id.as_ref().is_some_and(|value| value != &cycle.cycle_id) {
                    return Err(Error::Invalid("List Records: Keep Both Cycle Selections Consistent".into()));
                }
                scope.cycle_id = Some(cycle.cycle_id.clone());
            }
        }
    }
    if context.caller.is_some() {
        if matches!(request.scope.as_ref().and_then(|scope| scope.kind.as_ref()), Some(record_scope::Kind::Cycle(_))) {
            return Err(Error::Permission("List Records: Select the Calling Execution Instead of a Cycle".into()));
        }
        let execution = context.resolve_execution(scope.execution_id.as_deref(), ID)?.to_owned();
        scope.execution_id = Some(execution);
    } else if scope.execution_id.is_none() && scope.cycle_id.is_none() {
        return Err(Error::Invalid("List Records: Select an Execution or Cycle".into()));
    }
    if !request.step.is_empty() {
        if scope.step_id.as_ref().is_some_and(|step| step != &request.step) {
            return Err(Error::Invalid("List Records: Keep Both Step Selections Consistent".into()));
        }
        scope.step_id = Some(request.step.clone());
    }
    if let Some(id) = &scope.execution_id {
        let cut = context.host.store().metadata(id)?;
        if context.caller.is_some() && scope.cycle_id.as_ref().is_some_and(|cycle| cycle != &cut.execution.cycle) {
            return Err(Error::Permission("List Records: Select the Calling Execution's Cycle".into()));
        }
    }
    let response = read(&context.host.store(), &context.settings, &scope, request, after)?;
    crate::host::bounded_reply(context, response)
}

/* === Private Functions === */

/// One Page at a Cut; Only a List's Opening Page Carries the Population, So Each Cut Computes It Once.
fn read(
    store: &Store, settings: &ClientSettings, scope: &EvidenceScope, mut request: RecordsListRequest, after: Option<&ReadCut>,
) -> Result<RecordsListResponse> {
    let owner = match (&scope.execution_id, &scope.cycle_id) {
        (Some(execution), _) => EvidenceOwner::Execution(execution),
        (None, Some(cycle)) => EvidenceOwner::Cycle(cycle),
        (None, None) => return Err(Error::Invalid("List Records: Select an Execution or Cycle".into())),
    };
    let page = request.page.take().unwrap_or_default();
    let limit = crate::host::projection::limit(page.page_size, settings.page_items);
    let maximum = if page.max_bytes == 0 {
        settings.message_bytes
    } else {
        usize::try_from(page.max_bytes).unwrap_or(usize::MAX).min(settings.message_bytes)
    };
    if !page.page_token.is_empty() && request.at.is_none() {
        return Err(Error::Invalid("List Records: Continue with the Returned Read Cut".into()));
    }
    let at = request.at.take();
    let position = if let Some(at) = &at {
        if at.positions.len() != 1 || !at.revisions.is_empty() {
            return Err(Error::Invalid("List Records: Use Its Returned Evidence Cut".into()));
        }
        store.evidence_position(at.positions.first())?
    } else {
        store.evidence_position(None)?
    };
    let cut = ReadCut {
        positions: vec![position.clone()],
        revisions: Vec::new(),
    };
    let floor = if let Some(after) = after {
        if after.positions.len() != 1
            || !after.revisions.is_empty()
            || after.positions[0].history != position.history
            || after.positions[0].sequence > position.sequence
        {
            return Err(Error::Precondition("Watch Records: A Retained History Was Removed; Resynchronize".into()));
        }
        after.positions[0].sequence
    } else {
        0
    };
    let mut digest = Sha256::new();
    digest.update(scope.encode_to_vec());
    digest.update(request.encode_to_vec());
    digest.update(cut.encode_to_vec());
    digest.update(floor.to_be_bytes());
    let binding = digest.finalize().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let mut scanned = floor;
    if !page.page_token.is_empty() {
        let (key, offset) =
            page.page_token.split_once(':').ok_or_else(|| Error::Invalid("List Records: Use the Returned Page Token".into()))?;
        scanned = offset.parse().map_err(|_| Error::Invalid("List Records: Use the Returned Page Position".into()))?;
        if key != binding || scanned < floor || scanned > position.sequence {
            return Err(Error::Invalid("List Records: Keep the Selection and Cut for Every Page".into()));
        }
    }
    let (reader, _cancellation) = store.read_session()?;
    reader.evidence_position(Some(&position))?;
    let batch = NonZeroUsize::new(limit + 1).unwrap();
    let mut executions = HashMap::new();
    let mut response = RecordsListResponse {
        resolved_at: Some(cut),
        ..Default::default()
    };
    if after.is_none() && page.page_token.is_empty() {
        (response.count, response.last, response.schema) =
            population(&reader, owner, scope, &request, position.sequence, batch, &mut executions)?;
        if response.encoded_len() > maximum {
            return Err(Error::Bound("List Records: Narrow the Selection to Fit Its Population Metadata".into()));
        }
    }
    let logs = kind_matches(&request, "dokime.log");
    let mut through = position.sequence;
    let mut more;
    'read: loop {
        let entries = reader.evidence_entries(owner, scanned, through, batch, request.latest, logs)?;
        more = entries.len() == batch.get();
        for (sequence, execution, evidence) in entries.into_iter().take(limit) {
            let frozen = metadata(&reader, &mut executions, &execution)?;
            if let Some(record) = matching(scope, &request, frozen, &evidence)? {
                response.records.push(record);
                response.next_page_token = format!("{binding}:{sequence}");
                if response.encoded_len() > maximum {
                    response.records.pop();
                    if response.records.is_empty() {
                        return Err(Error::Bound("List Records: Narrow the Record to Fit the Reply Byte Bound".into()));
                    }
                    more = true;
                    break 'read;
                }
                if request.latest && response.records.len() == limit {
                    break 'read;
                }
            }
            if request.latest {
                through = sequence - 1;
            } else {
                scanned = sequence;
            }
        }
        // A Latest Page Reads Older Batches Until It Fills; Other Pages Continue From Their Token.
        if !(request.latest && more) {
            break;
        }
    }
    if request.latest {
        response.records.reverse();
        more = false;
    }
    response.next_page_token = if more { format!("{binding}:{scanned}") } else { String::new() };
    Ok(response)
}

/// The Selection's Count, Last Record and Frozen Schema at a Cut.
fn population(
    reader: &Store, owner: EvidenceOwner<'_>, scope: &EvidenceScope, request: &RecordsListRequest, through: u64, batch: NonZeroUsize,
    executions: &mut HashMap<String, ExecutionCut>,
) -> Result<(u64, Option<CapturedRecord>, Option<Schema>)> {
    // Owner and Record-Type Selections Add Each Kind's Stored Count; Any Other Filter Reads the Owner's Records Once.
    let tallied = request.between.is_none()
        && request.versions.is_empty()
        && request.selection.as_ref().is_none_or(|selection| selection.sources.is_empty() && selection.severities.is_empty())
        && *scope
            == EvidenceScope {
                execution_id: scope.execution_id.clone(),
                cycle_id: scope.cycle_id.clone(),
                ..Default::default()
            };
    let logs = kind_matches(request, "dokime.log");
    let (mut count, mut last, mut schema, mut heterogeneous) = (0, None::<(u64, CapturedRecord)>, None, false);
    let mut compared = HashSet::new();
    let mut entries = if tallied { reader.evidence_tallies(owner, through)? } else { Vec::new() };
    let mut cursor = 0;
    loop {
        if !tallied {
            let page = reader.evidence_entries(owner, cursor, through, batch, false, logs)?;
            entries = page.into_iter().map(|(sequence, execution, evidence)| (sequence, 1, execution, evidence)).collect();
        }
        if entries.is_empty() {
            break;
        }
        for (sequence, weight, execution, evidence) in entries.drain(..) {
            cursor = sequence;
            let frozen = metadata(reader, executions, &execution)?;
            let Some(record) = matching(scope, request, frozen, &evidence)? else {
                continue;
            };
            count += weight;
            // Each Execution's Record Type Has One Frozen Schema, So It Is Compared Once.
            if !heterogeneous && compared.insert((execution, record.record_type.clone())) {
                let candidate = record_schema(reader, frozen, &record.record_type)?;
                if compared.len() == 1 {
                    schema = candidate;
                } else if schema != candidate {
                    if !request.record_type.is_empty() {
                        return Err(Error::Invalid("List Records: Select One Frozen Record Schema Across Executions".into()));
                    }
                    heterogeneous = true;
                    schema = None;
                }
            }
            if last.as_ref().is_none_or(|(newest, _)| *newest < sequence) {
                last = Some((sequence, record));
            }
        }
        if tallied {
            break;
        }
    }
    Ok((count, last.map(|(_, record)| record), schema))
}

/// The Record an Evidence Entry Projects When It Matches the Scope and Selection.
fn matching(
    scope: &EvidenceScope, request: &RecordsListRequest, cut: &ExecutionCut, evidence: &Evidence,
) -> Result<Option<CapturedRecord>> {
    if !crate::host::evidence::selection::scope_matches(Some(scope), cut, evidence) {
        return Ok(None);
    }
    Ok(crate::host::evidence::selection::project(cut, evidence)?.filter(|record| record_matches(request, record)))
}

/// Each Execution's Frozen Metadata, Read Once per Page.
fn metadata<'a>(reader: &Store, executions: &'a mut HashMap<String, ExecutionCut>, execution: &str) -> Result<&'a ExecutionCut> {
    if !executions.contains_key(execution) {
        executions.insert(execution.to_owned(), reader.metadata(execution)?);
    }
    Ok(&executions[execution])
}

fn record_schema(reader: &Store, cut: &ExecutionCut, kind: &str) -> Result<Option<Schema>> {
    let (types, message) = if kind == "dokime.log" {
        (dokime_protocol::descriptor_pool().clone(), "dokime.host.v1.evidence.LogsAppendRequest".to_owned())
    } else {
        let catalog = reader.frozen_catalog(&cut.execution.catalog)?;
        let mut message = None;
        for section in &catalog.declarations.sections {
            if section.r#type != "dokime.model.v1.RecordContracts" {
                continue;
            }
            for record in RecordContracts::decode(section.payload.as_slice())?.records {
                if record.metadata.as_ref().is_some_and(|metadata| metadata.identifier == kind) {
                    message = Some(record.message);
                }
            }
        }
        let Some(message) = message else {
            return Ok(None);
        };
        let pool = catalog
            .pool
            .as_ref()
            .ok_or_else(|| Error::Invalid("List Records: Restore Its Frozen Record Descriptors".into()))?
            .as_ref()
            .map_err(|source| Error::Invalid(format!("List Records: Read the Frozen Schema: {source}")))?;
        (pool.clone(), message)
    };
    let descriptor =
        types.get_message_by_name(&message).ok_or_else(|| Error::Invalid("List Records: Restore the Frozen Record Message".into()))?;
    let fields = descriptor
        .fields()
        .map(|field| {
            let value_type = if field.is_list() || field.is_map() {
                FieldType::Array
            } else {
                match field.kind() {
                    Kind::Bool => FieldType::Boolean,
                    Kind::Int32 | Kind::Sint32 | Kind::Sfixed32 | Kind::Enum(_) => FieldType::Integer,
                    Kind::Int64 | Kind::Sint64 | Kind::Sfixed64 => FieldType::Int64,
                    Kind::Uint32 | Kind::Fixed32 | Kind::Uint64 | Kind::Fixed64 => FieldType::Uint64,
                    Kind::Float | Kind::Double => FieldType::Float64,
                    Kind::String => FieldType::Text,
                    Kind::Message(message) if message.full_name() == "google.protobuf.Timestamp" => FieldType::Datetime,
                    _ => FieldType::Object,
                }
            };
            Field {
                id: field.name().into(),
                value_type: value_type as i32,
                nullable: field.supports_presence(),
                unit: None,
            }
        })
        .collect();
    Ok(Some(Schema {
        identity: message,
        versions: vec![1],
        fields,
    }))
}

/// Whether a Request Selects a Record Type; Logs Join Records Only When Selected by Name or Pattern.
fn kind_matches(request: &RecordsListRequest, record_type: &str) -> bool {
    let record_types = request.selection.as_ref().map_or(&[][..], |selection| selection.record_types.as_slice());
    if request.record_type.is_empty() && record_types.is_empty() {
        return record_type != "dokime.log";
    }
    (request.record_type.is_empty() || request.record_type == record_type)
        && (record_types.is_empty() || record_types.iter().any(|pattern| crate::host::evidence::selection::matches(pattern, record_type)))
}

fn record_matches(request: &RecordsListRequest, record: &CapturedRecord) -> bool {
    let selection = request.selection.as_ref();
    let kind_matches = kind_matches(request, &record.record_type);
    let source_matches = selection.is_none_or(|selection| {
        selection.sources.is_empty()
            || selection.sources.iter().any(|pattern| crate::host::evidence::selection::matches(pattern, &record.source))
    });
    let severity_matches =
        selection.is_none_or(|selection| selection.severities.is_empty() || selection.severities.contains(&record.severity));
    let version_matches = request.versions.is_empty() || request.versions.contains(&record.schema_version);
    let time = record.timestamp.as_ref().map(|time| (time.seconds, time.nanos));
    let in_window = request.between.as_ref().is_none_or(|window| {
        window.start.as_ref().is_none_or(|start| time.is_some_and(|time| time >= (start.seconds, start.nanos)))
            && window.end.as_ref().is_none_or(|end| time.is_some_and(|time| time <= (end.seconds, end.nanos)))
    });
    kind_matches && source_matches && severity_matches && version_matches && in_window
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{CapturedRecord, ClientSettings, EvidenceScope, Message, RecordsListRequest, read, record_matches};
    use dokime_protocol::host::evidence::{CapturedRecordSelection, RecordsAppendRequest};
    use dokime_protocol::model::{Import, Origin, Severity, Window, origin};
    use dokime_storage::{Evidence, Execution, Store};
    use harmos_protocol::model::PageRequest;
    use prost_types::Timestamp;
    use std::time::Duration;

    #[test]
    fn the_newest_page_and_a_resumed_read_cost_the_same_however_long_the_run() -> crate::Result<()> {
        let settings = ClientSettings {
            read_timeout: Duration::from_secs(1),
            mutation_timeout: Duration::from_secs(1),
            watch_timeout: Duration::from_secs(1),
            max_cases: 1,
            page_items: 100,
            message_bytes: 1 << 20,
            stream_buffer: 1,
        };
        let scope = EvidenceScope {
            execution_id: Some("run".into()),
            ..Default::default()
        };
        let newest = RecordsListRequest {
            latest: true,
            page: Some(PageRequest { page_size: 10, ..Default::default() }),
            ..Default::default()
        };
        let mut costs = Vec::new();
        for older in [20, 400] {
            // A Run Holds Older Records Between Its Logs, Then Its Ten Newest.
            let root = tempfile::tempdir().map_err(dokime_storage::Error::from)?;
            let store = Store::open(root.path())?;
            store.create(&Execution {
                identifier: "run".into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                ..Default::default()
            })?;
            let append = |kind: &str, payload: Vec<u8>| {
                store.append(
                    "run",
                    Evidence {
                        kind: kind.into(),
                        payload,
                        ..Default::default()
                    },
                )
            };
            let record = |value: u32| {
                let request = RecordsAppendRequest {
                    payload: value.to_be_bytes().to_vec(),
                    ..Default::default()
                };
                append("record:reading", request.encode_to_vec())
            };
            for value in 0..older + 10 {
                record(value)?;
                if value % 10 == 0 {
                    append("log", Vec::new())?;
                }
            }

            // The Operator Opens the Newest Page With the Run's Population.
            let steps = store.evidence_steps();
            let page = read(&store, &settings, &scope, newest.clone(), None)?;
            let opened = store.evidence_steps() - steps;
            let values = page.records.iter().map(|record| u32::from_be_bytes(record.payload[..].try_into().unwrap())).collect::<Vec<_>>();
            assert_eq!(values, (older..older + 10).collect::<Vec<_>>());
            assert_eq!(page.count, u64::from(older + 10));
            assert_eq!(page.last.as_ref(), page.records.last());
            assert!(page.next_page_token.is_empty());
            let mut filtered = newest.clone();
            filtered.selection = Some(CapturedRecordSelection {
                sources: vec!["*".into()],
                ..Default::default()
            });
            assert_eq!(read(&store, &settings, &scope, filtered, None)?.count, page.count);

            // A Reopened Watch Resumes From the Page's Cut and Delivers Only the Record Appended Since.
            record(older + 10)?;
            let steps = store.evidence_steps();
            let resumed = read(&store, &settings, &scope, RecordsListRequest::default(), page.resolved_at.as_ref())?;
            let reopened = store.evidence_steps() - steps;
            assert_eq!(resumed.records.len(), 1);
            assert_eq!(resumed.records[0].payload, (older + 10).to_be_bytes());
            costs.push((opened, reopened));
        }
        assert_eq!(costs[0], costs[1]);
        Ok(())
    }

    #[test]
    fn record_population_and_page_use_the_same_type_version_and_source_window() {
        let mut request = RecordsListRequest {
            record_type: "reading".into(),
            versions: vec![2],
            between: Some(Window {
                start: Some(Timestamp { seconds: 10, nanos: 5 }),
                end: Some(Timestamp { seconds: 11, nanos: 0 }),
            }),
            selection: Some(CapturedRecordSelection {
                sources: vec!["sensor.*".into()],
                severities: vec![Severity::Info as i32],
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut record = CapturedRecord {
            record_type: "reading".into(),
            schema_version: 2,
            source: "sensor.a".into(),
            severity: Severity::Info as i32,
            timestamp: Some(Timestamp { seconds: 10, nanos: 5 }),
            ..Default::default()
        };
        assert!(record_matches(&request, &record));
        record.timestamp.as_mut().unwrap().nanos = 4;
        assert!(!record_matches(&request, &record));
        record.timestamp = Some(Timestamp { seconds: 11, nanos: 0 });
        assert!(record_matches(&request, &record));
        record.timestamp.as_mut().unwrap().nanos = 1;
        assert!(!record_matches(&request, &record));
        request.between = None;
        record.schema_version = 1;
        assert!(!record_matches(&request, &record));
        record.schema_version = 2;
        record.source = "other".into();
        assert!(!record_matches(&request, &record));
    }

    #[test]
    fn logs_require_an_explicit_record_selection() {
        let record = CapturedRecord {
            record_type: "dokime.log".into(),
            ..Default::default()
        };
        let mut request = RecordsListRequest::default();
        assert!(!record_matches(&request, &record));
        request.selection = Some(CapturedRecordSelection {
            record_types: vec!["dokime.*".into()],
            ..Default::default()
        });
        assert!(record_matches(&request, &record));
        request.record_type = "reading".into();
        assert!(!record_matches(&request, &record));
    }
}

crate::native::unary!(RecordsListRequest, RecordsListResponse, context, "dokime.host.v1.evidence", "Records", "List");
