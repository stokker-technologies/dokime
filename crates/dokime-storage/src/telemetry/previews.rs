/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Durable Adaptive Time Envelopes, Kept as Harmos Bucket Summary Continuations

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroU64;
use std::sync::Arc;

// Third Party Imports
use arrow_array::{Array, BinaryArray, RecordBatch, StructArray};
use arrow_schema::{DataType, Fields};
use harmos_domain::model::storage::StorageCursor;
use harmos_domain::model::storage::query::scalar::ScalarValue;
use harmos_domain::model::storage::query::transform::filter::{Clause, Compare, Condition, Filter, Term};
use harmos_domain::model::storage::query::transform::statistics::BucketSummary;
use harmos_domain::model::storage::query::{Query, RowSlice, Source, StreamSelection};
use harmos_query::QueryArrow;
use harmos_query::transform::{FieldPath, Transform};
use harmos_query::{Buckets, OrderedSummary};
use rusqlite::{OptionalExtension, params};

// Local Imports
use super::config::PreviewSettings;
use crate::{BatchSelection, Error, NumericBin, NumericWindow, Result, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// A Field's Adaptive Time Buckets, Typed Totals and Value Histogram at One Cut.
pub(crate) type Envelope = Buckets;

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    /// A Field's Envelope Through a Window's Cut When the Window Selects Every Value of the Field: the Saved
    /// Envelope, Extended by Harmos With the Rows Committed After It.
    pub(crate) fn envelope(&self, window: NumericWindow<'_>) -> Result<Option<Envelope>> {
        if window.after != 0 || self.has_projection(window)? {
            return Ok(None);
        }
        let saved = {
            let connection = self.reader()?;
            let Some(file) = self.stream_file(&connection, window.execution, window.stream)? else {
                return Ok(None);
            };
            let saved: Option<(i64, i64, i64, Vec<u8>)> = connection
                .prepare_cached("SELECT through,start_ns,end_ns,payload FROM stream_previews WHERE file=?1 AND field=?2")?
                .query_row(params![file, window.field], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))
                .optional()?;
            // Only a Whole-Stream Read May Stand In for Previews the Writer Has Not Saved Yet.
            if saved.is_none()
                && (window.start_ns != i64::MIN
                    || window.end_ns != i64::MAX
                    || connection
                        .prepare_cached("SELECT EXISTS(SELECT 1 FROM stream_previews WHERE file=?1)")?
                        .query_row([file], |row| row.get(0))?
                    || connection
                        .prepare_cached("SELECT COALESCE(MAX(last),0) FROM arrow_chunks WHERE file=?1")?
                        .query_row([file], |row| row.get::<_, i64>(0))? as u64
                        > window.through)
            {
                return Ok(None);
            }
            saved
        };
        let prior = match saved {
            Some((through, start_ns, end_ns, payload)) => {
                if window.through < through as u64 || window.start_ns > start_ns || window.end_ns < end_ns {
                    return Ok(None);
                }
                Some((through as u64, payload))
            }
            None => None,
        };
        let partial = prior.is_none();
        let selection = BatchSelection {
            after: prior.as_ref().map_or(0, |(through, _)| *through),
            ..BatchSelection::from(window)
        };
        let Some(read) = self.stream_read(selection, &[window.field.to_owned()])? else {
            return Ok(None);
        };
        if read.through < selection.after {
            return Ok(None);
        }
        let at = read.snapshot.at().clone();
        let cut = StorageCursor {
            history: at.history.clone(),
            sequence: read.through,
        };
        let plan = plan(self.storage_settings().previews, window.field, cut, prior.map(|(_, payload)| payload));
        let mut transforms = Vec::new();
        // Rows Past the Window's Cut Stay Out of the Envelope.
        if read.through < at.sequence {
            transforms.push(Transform::Filter(Filter {
                clauses: vec![Clause {
                    terms: vec![Term {
                        field: FieldPath::from("_storage.position"),
                        condition: Condition::Compare {
                            op: Compare::Le,
                            value: ScalarValue::Unsigned(read.through),
                        },
                        negate: false,
                    }],
                }],
            }));
        }
        transforms.push(Transform::BucketSummary(plan));
        let bounded = window.start_ns != i64::MIN || window.end_ns != i64::MAX;
        let query = Query {
            at,
            source: Source::Stream(StreamSelection {
                source_start: bounded.then(|| super::reader::time(window.start_ns)),
                source_end: bounded.then(|| super::reader::time(window.end_ns.saturating_add(1))),
                ..read.selection.clone()
            }),
            merge: None,
            transforms,
            slice: RowSlice::default(),
        };
        let envelope = self.summarize(query, Arc::clone(&read.snapshot));
        self.check_read()?;
        match envelope {
            Ok(envelope) if partial && envelope.buckets().len() == 0 => Ok(None),
            Ok(envelope) => Ok(Some(envelope)),
            // An Envelope of Other Settings, or a Whole-Stream Rebuild Past the Query Budget, Falls Back to the Rows.
            Err(error) => {
                tracing::debug!(%error, stream = window.stream, field = window.field, "field envelope unavailable");
                Ok(None)
            }
        }
    }

    pub(crate) fn preview_bins(&self, window: NumericWindow<'_>) -> Result<Option<Vec<NumericBin>>> {
        let Some(mut envelope) = self.envelope(window)? else {
            return Ok(None);
        };
        envelope.fit(window.bins.get(), &mut || Ok(()))?;
        Ok(Some(envelope.buckets().map(bin).collect()))
    }

    pub(crate) fn has_projection(&self, window: NumericWindow<'_>) -> Result<bool> {
        let plan = self.projection.lock().map_err(|_| Error::Data("restart after the projection lock failed"))?;
        Ok(plan.as_ref().is_some_and(|p| {
            p.cut.execution.identifier == window.execution
                && p.stream == window.stream
                && (!p.filters.is_empty() || p.fields.contains_key(window.field) || p.group.is_some())
        }))
    }

    /// Run a Bucket Summary Query and Decode the Envelope Its Continuation Holds.
    fn summarize(&self, query: Query, snapshot: Arc<harmos_storage::Snapshot>) -> Result<Envelope> {
        let storage = self.storage()?;
        let mut reader = self.block(storage.query_snapshot(query, snapshot))??;
        while let Some(output) = self.block(reader.next())?? {
            let QueryArrow::Batch(batch) = output else { continue };
            let batch = batch.as_record_batch();
            let continuation = batch
                .column_by_name("continuation")
                .and_then(|column| column.as_any().downcast_ref::<BinaryArray>())
                .filter(|column| !column.is_empty() && column.is_valid(0))
                .ok_or(Error::Corrupt("bucket summary continuation missing"))?;
            return Ok(Buckets::decode(continuation.value(0))?);
        }
        Err(Error::Corrupt("bucket summary returned no rows"))
    }
}

/* === Public Functions === */

/// The Bucket Summary Plan of One Field's Envelope; the Writer and Readers Share It.
pub(crate) fn plan(settings: PreviewSettings, field: &str, cut: StorageCursor, prior: Option<Vec<u8>>) -> BucketSummary {
    BucketSummary {
        time: FieldPath::from("_storage.source_time"),
        position: FieldPath::from("_storage.position"),
        value: FieldPath::from(format!("payload.{field}").as_str()),
        width_ns: NonZeroU64::new(settings.bucket_interval.as_nanos().clamp(1, u128::from(u64::MAX)) as u64).unwrap_or(NonZeroU64::MIN),
        max_buckets: settings.bucket_count,
        histogram: Some(settings.histogram_bins),
        source_cut: cut,
        prior,
    }
}

/// A Field's Envelope at a Cut, Continuing a Saved One.
pub(crate) fn open(settings: PreviewSettings, field: &str, cut: StorageCursor, prior: Option<Vec<u8>>) -> Result<Envelope> {
    Ok(Buckets::new(&plan(settings, field, cut, prior), &mut || Ok(()))?)
}

/// The Earliest and Latest Source Times of an Envelope's Values.
pub(crate) fn bounds(envelope: &Envelope) -> Option<(i64, i64)> {
    Some((envelope.buckets().next()?.first.time_ns, envelope.buckets().last()?.last.time_ns))
}

/// One Display Bin: Its Time Span, Count, Extremes and Edge Values.
pub(crate) fn bin(bucket: &OrderedSummary) -> NumericBin {
    NumericBin {
        start_ns: bucket.first.time_ns,
        end_ns: bucket.last.time_ns,
        count: bucket.count(),
        first_ns: bucket.first.time_ns,
        last_ns: bucket.last.time_ns,
        min_ns: bucket.min.time_ns,
        max_ns: bucket.max.time_ns,
        min: bucket.min.value,
        max: bucket.max.value,
        first: bucket.first.value,
        last: bucket.last.value,
    }
}

/// The Numeric Payload Fields of a Stored Sample Chunk, by Dotted Path.
pub(crate) fn numeric_fields(batch: &RecordBatch) -> Result<Vec<String>> {
    let payload = batch
        .column_by_name("payload")
        .and_then(|payload| payload.as_any().downcast_ref::<StructArray>())
        .ok_or(Error::Corrupt("stored sample payload differs"))?;
    let mut fields = Vec::new();
    numeric(payload.fields(), "", &mut fields);
    Ok(fields)
}

/* === Private Functions === */

fn numeric(fields: &Fields, prefix: &str, output: &mut Vec<String>) {
    for field in fields {
        let name = if prefix.is_empty() { field.name().clone() } else { format!("{prefix}.{}", field.name()) };
        match field.data_type() {
            DataType::Struct(fields) => numeric(fields, &name, output),
            kind if kind.is_integer() || matches!(kind, DataType::Float32 | DataType::Float64) => output.push(name),
            _ => (),
        }
    }
}

/* === Tests === */
