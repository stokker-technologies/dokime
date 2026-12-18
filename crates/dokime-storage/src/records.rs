/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Facts as Harmos Records
//
// Every log line, step mark, prompt, answer, outcome and plugin record is one Harmos record scoped to its execution
// and written through the storage manager's queue, so it shares one sequence with stream samples. Its position is
// that sequence: increasing per execution, never contiguous. Reads select the backend's record rows directly
// through the scope index; the row's item is the fact's kind, so one kind is one index range.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{Duration, UNIX_EPOCH};

// Third Party Imports
use harmos_domain::schema::graph::Schema;
use harmos_domain::{Identifier, Message as _};
use harmos_storage::{RecordInput, SchemaKey};
use rusqlite::{Connection, OptionalExtension, ToSql, params, params_from_iter};
use sha2::{Digest, Sha256};

// Local Imports
use crate::persisted::{self, Scope};
use crate::{Error, Evidence, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Which of One Execution's Facts a Read Selects.
pub(crate) struct Selection<'a> {
    pub execution: &'a str,
    /// Every Kind When Empty.
    pub kinds: &'a [&'a str],
    pub after: u64,
    pub through: u64,
    pub limit: Option<usize>,
    pub latest: bool,
}

/// A Stored Fact With What Only Storage Knows About It.
pub(crate) struct Stored {
    pub evidence: Evidence,
    pub resource: String,
    pub fingerprint: Vec<u8>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Selection<'_> {
    pub(crate) fn all(execution: &str, through: u64) -> Selection<'_> {
        Selection {
            execution,
            kinds: &[],
            after: 0,
            through,
            limit: None,
            latest: false,
        }
    }
}

/* === Public Functions === */

/// The Schema Every Execution Fact Is Stored Under.
pub(crate) fn schema() -> &'static (SchemaKey, Schema) {
    static SCHEMA: OnceLock<(SchemaKey, Schema)> = OnceLock::new();
    SCHEMA.get_or_init(|| persisted::bindings::schema::<persisted::records::Evidence>().expect("declared evidence schema"))
}

/// The Schema Key as the Backend's Row Table Spells It.
pub(crate) fn schema_text() -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    TEXT.get_or_init(|| serde_json::to_string(&schema().0).expect("encodable evidence schema key"))
}

/// The Scope Owning an Execution's Facts.
pub(crate) fn scope(execution: &str) -> Result<Identifier> {
    Scope::Execution(execution).identifier()
}

/// The Row Item of a Kind: Kinds Separate Their Namespace With `:`, Which Identifiers Spell `/`, So Kinds Never Hold `/`.
pub(crate) fn item(kind: &str) -> Result<Identifier> {
    let invalid = |reason: &dyn std::fmt::Display| Error::Invalid(format!("Append Evidence: Use a Valid Kind {kind:?}: {reason}"));
    if kind.contains('/') {
        return Err(invalid(&"a kind never holds `/`"));
    }
    Identifier::new(kind.replace(':', "/")).map_err(|source| invalid(&source))
}

/// The Kind a Row Item Names.
pub(crate) fn kind(item: &str) -> String {
    item.replace('/', ":")
}

/// The Row Source Naming an Admitting Request, So a Replay Finds It Through the Scope's Source Index.
pub(crate) fn request(operation: &str, request: &str) -> Identifier {
    let mut digest = Sha256::new();
    for part in [operation, request] {
        digest.update((part.len() as u64).to_le_bytes());
        digest.update(part.as_bytes());
    }
    let digest = digest.finalize();
    Identifier::new(format!("request/{}", digest.iter().map(|byte| format!("{byte:02x}")).collect::<String>()))
        .expect("hex request identifier")
}

/// The Stored Fingerprint of a Request's Content: Its Digest, So a Fact Never Stores Its Request a Second Time.
pub(crate) fn fingerprint(content: &[u8]) -> Vec<u8> {
    Sha256::digest(content).to_vec()
}
/// One Fact as the Record the Storage Manager Admits, With the Request and Resource It Answers.
pub(crate) fn input(execution: &str, evidence: &Evidence, request: Option<(Identifier, &[u8])>, resource: &str) -> Result<RecordInput> {
    let (source, fingerprint) = request.map(|(source, fingerprint)| (Some(source), fingerprint.to_vec())).unwrap_or_default();
    let stored = persisted::records::Evidence {
        step: evidence.step.clone(),
        operation: evidence.operation.clone(),
        attempt: evidence.attempt,
        receipt_ns: evidence.receipt_ns,
        payload: evidence.payload.clone(),
        resource: resource.to_owned(),
        fingerprint,
        source_ns: evidence.source_ns,
    };
    Ok(RecordInput {
        schema: schema().0.clone(),
        scope: Some(scope(execution)?),
        item: item(&evidence.kind)?,
        source,
        source_time: Some(time(evidence.source_ns)),
        payload: stored.encode(),
    })
}

/// Rebuild a Fact From Its Record Row's Position, Item and Payload.
pub(crate) fn decode(position: i64, item: &str, data: &[u8]) -> Result<Stored> {
    let stored = persisted::records::Evidence::decode(data)
        .map_err(|source| Error::Invalid(format!("Read Evidence: Restore a Valid Record: {source}")))?;
    Ok(Stored {
        evidence: Evidence {
            position: u64::try_from(position).map_err(|_| Error::Data("restore valid record positions"))?,
            kind: kind(item),
            step: stored.step,
            payload: stored.payload,
            source_ns: stored.source_ns,
            receipt_ns: stored.receipt_ns,
            operation: stored.operation,
            attempt: stored.attempt,
        },
        resource: stored.resource,
        fingerprint: stored.fingerprint,
    })
}

/// Read the Selected Facts in Position Order, Newest First When `latest`.
pub(crate) fn read(connection: &Connection, selection: &Selection<'_>) -> Result<Vec<Evidence>> {
    Ok(read_stored(connection, selection)?.into_iter().map(|stored| stored.evidence).collect())
}

/// Read the Selected Facts With Their Stored Request and Resource.
pub(crate) fn read_stored(connection: &Connection, selection: &Selection<'_>) -> Result<Vec<Stored>> {
    let scope = scope(selection.execution)?;
    let items = selection.kinds.iter().map(|kind| item(kind).map(|item| item.as_str().to_owned())).collect::<Result<Vec<_>>>()?;
    let kinds = if items.is_empty() { String::new() } else { format!(" AND item IN ({})", vec!["?"; items.len()].join(",")) };
    let (index, order) = match (items.len(), selection.latest) {
        (1, true) => ("storage_scope_records", "DESC"),
        (1, false) => ("storage_scope_records", "ASC"),
        (_, true) => ("storage_scope_position", "DESC"),
        (_, false) => ("storage_scope_position", "ASC"),
    };
    let limit = selection.limit.map(|limit| format!(" LIMIT {limit}")).unwrap_or_default();
    let mut statement = connection.prepare_cached(&format!(
        "SELECT position,item,data FROM storage_rows INDEXED BY {index} WHERE kind=2 AND scope=?1 AND schema_key=?2 AND position>?3 AND position<=?4{kinds} ORDER BY position {order}{limit}"
    ))?;
    let (scope, schema, after, through) = (scope.as_str(), schema_text(), sql(selection.after)?, sql(selection.through)?);
    let values = [&scope as &dyn ToSql, &schema, &after, &through].into_iter().chain(items.iter().map(|item| item as &dyn ToSql));
    let rows = statement.query_map(params_from_iter(values), row)?.collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(|(position, item, data)| decode(position, &item, &data)).collect()
}

/// The Fact at One Position of an Execution, if Any.
pub(crate) fn at(connection: &Connection, execution: &str, position: u64) -> Result<Option<Evidence>> {
    let row = connection
        .prepare_cached("SELECT position,item,data FROM storage_rows WHERE position=?1 AND kind=2 AND scope=?2 AND schema_key=?3")?
        .query_row(params![sql(position)?, scope(execution)?.as_str(), schema_text()], row)
        .optional()?;
    row.map(|(position, item, data)| decode(position, &item, &data).map(|stored| stored.evidence)).transpose()
}

/// The Fact a Request Admitted in an Execution, Found Through the Scope's Source Index.
pub(crate) fn requested(connection: &Connection, execution: &str, request: &Identifier) -> Result<Option<Stored>> {
    let row = connection
        .prepare_cached(
            "SELECT position,item,data FROM storage_rows INDEXED BY storage_scope_sources WHERE kind=2 AND scope=?1 AND stream=?2 AND schema_key=?3",
        )?
        .query_row(params![scope(execution)?.as_str(), request.as_str(), schema_text()], row)
        .optional()?;
    row.map(|(position, item, data)| decode(position, &item, &data)).transpose()
}

/// The Newest Set of a Resource Through a Position, Walking Its Kind's Facts Newest First.
pub(crate) fn resource(connection: &Connection, execution: &str, kind: &str, resource: &str, through: u64) -> Result<Option<Stored>> {
    let mut statement = connection.prepare_cached(
        "SELECT position,item,data FROM storage_rows INDEXED BY storage_scope_records WHERE kind=2 AND scope=?1 AND item=?2 AND position<=?3 AND schema_key=?4 ORDER BY position DESC",
    )?;
    let mut rows = statement.query(params![scope(execution)?.as_str(), item(kind)?.as_str(), sql(through)?, schema_text()])?;
    while let Some(found) = rows.next()? {
        let (position, item, data) = row(found)?;
        let stored = decode(position, &item, &data)?;
        if stored.resource == resource {
            return Ok(Some(stored));
        }
    }
    Ok(None)
}

/// How Many Facts of a Kind the Execution Held Through a Position, Counted in the Scope Index.
pub(crate) fn ordinal(connection: &Connection, execution: &str, kind: &str, through: u64) -> Result<u64> {
    let count: i64 = connection
        .prepare_cached(
            "SELECT COUNT(*) FROM storage_rows INDEXED BY storage_scope_records WHERE kind=2 AND scope=?1 AND item=?2 AND position<=?3 AND schema_key=?4",
        )?
        .query_row(params![scope(execution)?.as_str(), item(kind)?.as_str(), sql(through)?, schema_text()], |row| row.get(0))?;
    Ok(count as u64)
}

/// The Execution's Distinct Kinds, Skipped Through the Scope Index Without Walking Its Facts.
pub(crate) fn kinds(connection: &Connection, execution: &str) -> Result<Vec<String>> {
    let mut statement = connection.prepare_cached(
        "WITH RECURSIVE kinds(item) AS (SELECT MIN(item) FROM storage_rows INDEXED BY storage_scope_records WHERE kind=2 AND scope=?1
            UNION ALL SELECT (SELECT MIN(item) FROM storage_rows INDEXED BY storage_scope_records WHERE kind=2 AND scope=?1 AND item>kinds.item) FROM kinds WHERE item IS NOT NULL)
        SELECT item FROM kinds WHERE item IS NOT NULL",
    )?;
    let items = statement.query_map([scope(execution)?.as_str()], |row| row.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(items.iter().map(|item| kind(item)).collect())
}

/// How Many Facts of Each Kind an Execution, or Every Execution, Holds.
pub(crate) fn counts(connection: &Connection, execution: Option<&str>) -> Result<BTreeMap<String, u64>> {
    let (sql, scope) = match execution {
        Some(execution) => (
            "SELECT item,COUNT(*) FROM storage_rows INDEXED BY storage_scope_records WHERE kind=2 AND scope=?1 AND schema_key=?2 GROUP BY item",
            Some(scope(execution)?),
        ),
        None => ("SELECT item,COUNT(*) FROM storage_rows WHERE kind=2 AND ?1 IS NULL AND schema_key=?2 GROUP BY item", None),
    };
    let mut statement = connection.prepare_cached(sql)?;
    let rows = statement
        .query_map(params![scope.as_ref().map(Identifier::as_str), schema_text()], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut counts = BTreeMap::new();
    for (item, count) in rows {
        *counts.entry(kind(&item)).or_default() += count as u64;
    }
    Ok(counts)
}

/// The Position of an Execution's Newest Fact, Zero Before Its First.
pub(crate) fn last(connection: &Connection, execution: &str) -> Result<u64> {
    let last: Option<i64> = connection
        .prepare_cached("SELECT MAX(position) FROM storage_rows INDEXED BY storage_scope_position WHERE kind=2 AND scope=?1")?
        .query_row([scope(execution)?.as_str()], |row| row.get(0))?;
    Ok(last.unwrap_or(0) as u64)
}

/* === Private Functions === */

type Row = (i64, String, Vec<u8>);

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
}

fn sql(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| Error::Invalid("Read Evidence: Choose Positions Within Range".into()))
}

fn time(ns: i64) -> std::time::SystemTime {
    if ns < 0 { UNIX_EPOCH - Duration::from_nanos(ns.unsigned_abs()) } else { UNIX_EPOCH + Duration::from_nanos(ns as u64) }
}

/* === Tests === */
