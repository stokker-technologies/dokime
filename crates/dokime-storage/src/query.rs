/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Bounded Evidence Queries

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroUsize;
use std::result;

// Third Party Imports
use prost::Message;
use rusqlite::{OptionalExtension, ToSql, params, params_from_iter};

// Local Imports
use crate::execution::StepBoundary;
use crate::telemetry::catalog;
use crate::{Error, Evidence, Execution, ExecutionState, Result, Sample, SampleWindow, Store, store};

use dokime_protocol::host::EvidenceStatisticsRequest;
use dokime_protocol::host::EvidenceStatisticsResponse;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, Debug, PartialEq)]
pub struct ExecutionCut {
    pub execution: Execution,
    pub state: ExecutionState,
    pub seal: Vec<u8>,
    pub frontier: u64,
}

#[derive(Clone, PartialEq, Message)]
pub struct StatisticsRead {
    #[prost(message, optional, tag = "1")]
    pub request: Option<EvidenceStatisticsRequest>,

    /// The Selected Samples Lie After `after` and Through `through`, Within the Request's Source-Time Window; an Empty
    /// Range Selected None. Recording the Range, Not Each Position, Keeps a Month-Long Step's Read Small.
    #[prost(uint64, tag = "4")]
    pub after: u64,

    #[prost(uint64, tag = "5")]
    pub through: u64,

    #[prost(message, optional, tag = "3")]
    pub response: Option<EvidenceStatisticsResponse>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn cached_statistics(
        &self, execution: &str, request: &EvidenceStatisticsRequest, after: u64, through: u64,
    ) -> Result<Option<StatisticsRead>> {
        let key = (execution.into(), request.stream.clone(), request.field.clone(), after);
        let cache = self.statistics.lock().map_err(|_| Error::Invalid("Read Statistics: Restart After the Query Cache Failed".into()))?;
        Ok(cache
            .get(&key)
            .filter(|(frontier, read)| {
                *frontier == through
                    && read.request.as_ref().is_some_and(|cached| {
                        let mut cached = cached.clone();
                        if cached.field.is_empty() {
                            cached.field.clone_from(&request.field);
                        }
                        cached == *request
                    })
            })
            .map(|(_, read)| read.clone()))
    }
    pub fn cache_statistics(
        &self, execution: &str, request: &EvidenceStatisticsRequest, after: u64, through: u64, read: StatisticsRead,
    ) -> Result<()> {
        let key = (execution.into(), request.stream.clone(), request.field.clone(), after);
        self.statistics
            .lock()
            .map_err(|_| Error::Invalid("Read Statistics: Restart After the Query Cache Failed".into()))?
            .insert(key, (through, read));
        Ok(())
    }
    pub fn cut(&self, execution: &str) -> Result<ExecutionCut> {
        let connection = self.reader()?;
        let (state, payload, seal): (i32, Vec<u8>, Vec<u8>) = connection
            .query_row("SELECT state,payload,seal FROM executions WHERE id=?1", [execution], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?
            .ok_or_else(|| Error::NotFound(format!("Inspect Execution: Select an Existing Execution {execution}")))?;
        let state = ExecutionState::stored(state)?;
        if state != ExecutionState::Sealed && !seal.is_empty() {
            return Err(Error::Invalid("Inspect Execution: Seal Does Not Match Evidence; Restore a Valid Backup".into()));
        }
        if state == ExecutionState::Sealed {
            let mut verified =
                self.verified.lock().map_err(|_| Error::Invalid("Inspect Execution: Restart After Seal Verification Failed".into()))?;
            if verified.get(execution) != Some(&seal) {
                if store::digest(&connection, execution)? != seal {
                    return Err(Error::Invalid("Inspect Execution: Seal Does Not Match Evidence; Restore a Valid Backup".into()));
                }
                catalog::verify_files(self.database.parent().unwrap(), &connection, execution)?;
                verified.insert(execution.into(), seal.clone());
            }
        }
        let frontier = store::saved_position(&connection, execution)?;
        Ok(ExecutionCut {
            execution: Execution::decode(payload.as_slice())?,
            state,
            seal,
            frontier,
        })
    }
    pub fn sample_page(&self, execution: &str, stream: &str, after: u64, through: u64, limit: NonZeroUsize) -> Result<Vec<Sample>> {
        self.sample_window(SampleWindow {
            execution,
            streams: &[stream.into()],
            fields: &[],
            after: &[(stream.into(), after)],
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            latest: false,
            limit,
        })
    }
    pub fn evidence_page(&self, execution: &str, after: u64, through: u64, limit: NonZeroUsize) -> Result<Vec<Evidence>> {
        let connection = self.reader()?;
        let mut statement = connection
            .prepare("SELECT payload FROM evidence WHERE execution=?1 AND position>?2 AND position<=?3 ORDER BY position LIMIT ?4")?;
        let bytes = statement
            .query_map(params![execution, position(after)?, position(through)?, position(limit.get() as u64)?], |row| {
                row.get::<_, Vec<u8>>(0)
            })?
            .collect::<result::Result<Vec<_>, _>>()?;
        bytes.iter().map(|bytes| Evidence::decode(bytes.as_slice()).map_err(Into::into)).collect()
    }
    /// The Execution's Distinct Evidence Kinds, Skipped Through the Kind Index Without Walking Its Evidence.
    pub fn evidence_kinds(&self, execution: &str) -> Result<Vec<String>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare(
            "WITH RECURSIVE kinds(kind) AS (SELECT MIN(kind) FROM evidence WHERE execution=?1
                UNION ALL SELECT (SELECT MIN(kind) FROM evidence WHERE execution=?1 AND kind>kinds.kind) FROM kinds WHERE kind IS NOT NULL)
            SELECT kind FROM kinds WHERE kind IS NOT NULL",
        )?;
        Ok(statement.query_map([execution], |row| row.get(0))?.collect::<result::Result<Vec<_>, _>>()?)
    }
    /// One Page of the Execution's Evidence of One Kind After `after` Through `through`, Read Through the Kind Index.
    pub fn evidence_page_of_kind(
        &self, execution: &str, kind: &str, after: u64, through: u64, limit: NonZeroUsize,
    ) -> Result<Vec<Evidence>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare_cached(
            "SELECT payload FROM evidence INDEXED BY evidence_kind_position WHERE execution=?1 AND kind=?2 AND position>?3 AND position<=?4 ORDER BY position LIMIT ?5",
        )?;
        let bytes = statement
            .query_map(params![execution, kind, position(after)?, position(through)?, position(limit.get() as u64)?], |row| {
                row.get::<_, Vec<u8>>(0)
            })?
            .collect::<result::Result<Vec<_>, _>>()?;
        bytes.iter().map(|bytes| Evidence::decode(bytes.as_slice()).map_err(Into::into)).collect()
    }
    /// The Execution's Evidence of `kinds` Through `through` in Position Order, Read Through the Kind Index.
    pub fn evidence_of_kinds(&self, execution: &str, kinds: &[&str], through: u64) -> Result<Vec<Evidence>> {
        let connection = self.reader()?;
        let mut statement = connection.prepare(&format!(
            "SELECT payload FROM evidence INDEXED BY evidence_kind_position WHERE execution=?1 AND position<=?2 AND kind IN ({}) ORDER BY position",
            vec!["?"; kinds.len()].join(",")
        ))?;
        let through = position(through)?;
        let selection = [&execution as &dyn ToSql, &through].into_iter().chain(kinds.iter().map(|kind| kind as &dyn ToSql));
        let bytes =
            statement.query_map(params_from_iter(selection), |row| row.get::<_, Vec<u8>>(0))?.collect::<result::Result<Vec<_>, _>>()?;
        bytes.iter().map(|bytes| Evidence::decode(bytes.as_slice()).map_err(Into::into)).collect()
    }
    /// The Positions a Step Spans Through `frontier`, Found From the Step Marks Alone Through the Kind Index.
    pub fn step_range(&self, execution: &str, step: &str, frontier: u64) -> Result<(u64, u64)> {
        if step.is_empty() {
            return Ok((0, frontier));
        }
        let mut boundary = StepBoundary::default();
        for evidence in self.evidence_of_kinds(execution, &["step:start", "step:end"], frontier)? {
            boundary.observe(step, &evidence);
        }
        let start = boundary.start.ok_or_else(|| Error::Invalid(format!("Read Step Statistics: Select a Started Step {step}")))?;
        Ok((start, boundary.end.map(|end| end.saturating_sub(1)).unwrap_or(frontier)))
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn position(value: u64) -> Result<i64> {
    i64::try_from(value).map_err(|_| Error::Invalid("Query Evidence: Choose Positions and a Page Size Within Range".into()))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use crate::{Evidence, Execution, Result, Store};
    use dokime_protocol::model::{Import, Origin, origin};

    /// A Kind Read Returns One Execution's Selected Kinds, However Much Other Evidence the Store Holds.
    #[test]
    fn kind_reads_skip_other_kinds_and_executions() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path())?;
        for execution in ["asked", "other"] {
            store.create(&Execution {
                identifier: execution.into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                ..Default::default()
            })?;
            for kind in ["log", "prompt", "log", "answer", "log"] {
                store.append(execution, Evidence { kind: kind.into(), ..Default::default() })?;
            }
        }
        let read = store.evidence_of_kinds("asked", &["prompt", "answer"], store.cut("asked")?.frontier)?;
        assert_eq!(read.iter().map(|entry| entry.kind.as_str()).collect::<Vec<_>>(), ["prompt", "answer"]);
        assert_eq!(store.evidence_kinds("asked")?, ["answer", "log", "prompt"]);
        let frontier = store.cut("asked")?.frontier;
        let first = store.evidence_page_of_kind("asked", "log", 0, frontier, std::num::NonZeroUsize::new(2).unwrap())?;
        let rest = store.evidence_page_of_kind("asked", "log", first[1].position, frontier, std::num::NonZeroUsize::new(2).unwrap())?;
        assert_eq!((first.len(), rest.len()), (2, 1));
        assert!(first.iter().chain(&rest).all(|entry| entry.kind == "log"));
        Ok(())
    }
}
