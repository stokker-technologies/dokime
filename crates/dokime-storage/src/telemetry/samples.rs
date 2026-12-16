/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stream Samples Admitted Through the Harmos Writer

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

// Third Party Imports
use arrow_array::{Array, ArrayRef, RecordBatch, StringArray, StructArray, TimestampNanosecondArray, UInt64Array};
use arrow_schema::{DataType, Field, Fields, Schema, TimeUnit};
use harmos_domain::schema::graph;
use harmos_operations::execution::grpc::Dynamic;
use harmos_query::arrow::ArrowBatch;
use harmos_storage::writes::DecodedBatch;
use harmos_storage::{Identifier, MutationId, RecordInput, SchemaKey, StorageManager, StreamInput};
use rusqlite::{OptionalExtension, params};

// Local Imports
use super::layout;
use crate::{Error, Result, Sample, Store, records};

/* === Constants === */

/// The Most Samples One Columnar Append Carries, Within the Writer's Admission Bound.
const APPEND_ROWS: usize = 4096;

/* === Macros === */

/* === Type Aliases === */

/// Each Open Stream's Registered Storage Schema, by Execution and Stream.
pub(crate) type Targets = HashMap<(String, String), Arc<Target>>;

/* === Structs === */

/// Where One Execution Stream's Samples Go: Its Registered Schema and That Schema's Payload Layout.
pub(crate) struct Target {
    key: SchemaKey,
    schema: Arc<graph::Schema>,
    payload: DataType,
}

/// Samples Admitted but Not Yet Saved, Counted and Published Once Storage Saves Them.
pub(crate) struct Admitted {
    through: u64,
    execution: String,
    stream: String,
    rows: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Store {
    pub fn open_stream(&self, execution: &str, stream: &str) -> Result<()> {
        self.open_streams(execution, &[stream.to_owned()])
    }

    /// Open Execution Streams; Only an Open Stream of an Open Execution Accepts Samples.
    pub fn open_streams(&self, execution: &str, streams: &[String]) -> Result<()> {
        let mut connection = self.lock()?;
        crate::store::require_open(&connection, execution)?;
        for stream in streams {
            self.codec(&connection, execution, stream)?;
        }
        let transaction = connection.transaction()?;
        for stream in streams {
            let opened = transaction.execute("INSERT OR IGNORE INTO streams VALUES (?1,?2,0)", params![execution, stream])?;
            if opened == 0 {
                return Err(Error::Data("open each execution stream once"));
            }
        }
        transaction.commit()?;
        Ok(())
    }

    /// Stop an Execution's Streams; Closing the Execution Then Saves What They Admitted.
    pub fn close_streams(&self, execution: &str) -> Result<()> {
        self.lock()?.execute("UPDATE streams SET closed=1 WHERE execution=?1", [execution])?;
        self.targets
            .lock()
            .map_err(|_| Error::Data("restart after the stream target lock failed"))?
            .retain(|(owner, _), _| owner != execution);
        Ok(())
    }

    pub fn streams_closed(&self, execution: &str) -> Result<bool> {
        let connection = self.reader()?;
        let count: i64 =
            connection.query_row("SELECT COUNT(*) FROM streams WHERE execution=?1 AND closed=0", [execution], |row| row.get(0))?;
        Ok(count == 0)
    }

    /// Admit Rows a Stream Published, Each Its Source Time and Its Payload Under the Stream's Published Schema.
    ///
    /// The rows go to storage as they are, so the stream's registered schema must be the published one.
    pub async fn append_rows(
        &self, execution: &str, stream: &str, schema: &graph::Schema, sequence: u64, rows: Vec<(i64, Vec<u8>)>,
    ) -> Result<()> {
        let Some(count) = (!rows.is_empty()).then_some(rows.len() as u64) else { return Ok(()) };
        let target = self.target(execution, stream, Some(schema)).await?;
        if *target.schema != *schema {
            return Err(Error::Data("publish rows under the stream's frozen row"));
        }
        let scope = records::scope(execution)?;
        let destination = identifier(stream)?;
        let inputs = rows
            .into_iter()
            .enumerate()
            .map(|(index, (source_ns, payload))| StreamInput {
                record: RecordInput {
                    schema: target.key.clone(),
                    scope: Some(scope.clone()),
                    item: destination.clone(),
                    source: None,
                    source_time: Some(time(source_ns)),
                    payload,
                },
                stream: destination.clone(),
                sequence: sequence + index as u64,
            })
            .collect::<Vec<_>>();
        let through = self.storage()?.append_samples(inputs).await?;
        self.admitted(execution, stream, through.sequence, count)
    }

    /// Admit Consecutive Samples of One Stream as Columns: Source Times and Values Under the Stream's Row.
    pub async fn append_values(&self, execution: &str, stream: &str, sequence: u64, times: &[i64], values: &ArrayRef) -> Result<()> {
        if times.is_empty() {
            return Ok(());
        }
        if times.len() != values.len() {
            return Err(Error::Data("give every sample one source time"));
        }
        let target = self.target(execution, stream, None).await?;
        let values = layout::conform(values, &target.payload)?;
        let storage = self.storage()?;
        let scope = records::scope(execution)?;
        let destination = identifier(stream)?;
        for offset in (0..times.len()).step_by(APPEND_ROWS) {
            let count = APPEND_ROWS.min(times.len() - offset);
            let batch = columns(stream, &scope, sequence + offset as u64, &times[offset..offset + count], values.slice(offset, count))?;
            let batch = DecodedBatch {
                destination: destination.clone(),
                schema: target.key.clone(),
                data: ArrowBatch::try_new(batch)?,
            };
            let mutation = MutationId {
                window: storage.mutation_window()?.id,
                key: identifier(&format!(
                    "samples-{}-{}",
                    self.session,
                    self.mutations.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                ))?,
            };
            let through = storage.append_sample_batch(&mutation, Some(&scope), &batch).await?;
            self.admitted(execution, stream, through.sequence, count as u64)?;
        }
        Ok(())
    }

    /// Admit a Stream's Consecutive Interval Batch Rows, Expanded Into Their Samples, in One Append; Returns How Many
    /// They Held. A Backlog of Windows Then Costs One Write, Not One per Window.
    pub async fn append_intervals(&self, execution: &str, stream: &str, payloads: &[&[u8]], sequence: u64) -> Result<u64> {
        let codec = self.codec(&*self.reader()?, execution, stream)?;
        let mut times = Vec::new();
        let mut parts = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let interval = codec.interval(payload)?;
            let last = i128::from(interval.start_ns) + (interval.count as i128 - 1) * i128::from(interval.period_ns);
            i64::try_from(last).map_err(|_| Error::Data("keep interval sample times before 2262"))?;
            times.extend(
                (0..interval.count as u64).map(|index| interval.start_ns.wrapping_add(index.wrapping_mul(interval.period_ns) as i64)),
            );
            parts.push(interval.values);
        }
        let values = arrow_select::concat::concat(&parts.iter().map(AsRef::as_ref).collect::<Vec<_>>())?;
        self.append_values(execution, stream, sequence, &times, &values).await?;
        Ok(times.len() as u64)
    }

    /// Admit Samples Given as Encoded Rows of Their Streams' Frozen Messages, as Tools and Tests Write Them.
    pub async fn append_samples(&self, execution: &str, samples: &[Sample]) -> Result<()> {
        let mut streams = BTreeMap::<&str, Vec<&Sample>>::new();
        for sample in samples {
            streams.entry(sample.stream.as_str()).or_default().push(sample);
        }
        for (stream, samples) in streams {
            let codec = self.codec(&*self.reader()?, execution, stream)?;
            let owned = samples.iter().map(|sample| (*sample).clone()).collect::<Vec<_>>();
            let batch = codec.batch(&owned)?;
            let times = samples.iter().map(|sample| sample.source_ns).collect::<Vec<_>>();
            self.append_values(execution, stream, samples[0].sequence, &times, batch.column(1)).await?;
        }
        Ok(())
    }

    /// The Last Position Each Source of an Execution Published and Storage Saved in This Process, Streams by
    /// Identifier and Facts by Kind; None Once the Execution Closed or Before It Published Anything.
    pub fn published<T>(&self, execution: &str, read: impl FnOnce(&BTreeMap<String, u64>) -> T) -> Result<Option<T>> {
        let published = self.published.lock().map_err(|_| Error::Data("restart after the published position lock failed"))?;
        Ok(published.get(execution).map(read))
    }

    pub(crate) fn publish<'a>(&self, execution: &str, sources: impl IntoIterator<Item = (&'a str, u64)>) -> Result<()> {
        let mut published = self.published.lock().map_err(|_| Error::Data("restart after the published position lock failed"))?;
        let sources_of = published.entry(execution.to_owned()).or_default();
        for (source, position) in sources {
            match sources_of.get_mut(source) {
                Some(last) => *last = (*last).max(position),
                None => {
                    sources_of.insert(source.to_owned(), position);
                }
            }
        }
        Ok(())
    }

    /// Follow Storage's Saved Frontier, Counting and Publishing Samples as They Become Readable.
    pub(crate) fn follow_saved(&self, storage: StorageManager) {
        let store = self.clone();
        tokio::spawn(async move {
            // Storage Paces Its Flushes on the Host's Clock; a Held Clock Must Not Strand Admitted Samples, So Wall Time Bounds the Wait.
            let bound = store.settings.write_flush_interval.saturating_mul(2);
            let mut cursor = storage.status().saved;
            loop {
                match tokio::time::timeout(bound, storage.wait_saved_after(&cursor)).await {
                    Ok(Ok(saved)) => {
                        store.saved_through(saved.sequence);
                        cursor = saved;
                    }
                    Ok(Err(_)) => return,
                    Err(_) => {
                        let pending = store.admitted.lock().is_ok_and(|admitted| !admitted.is_empty());
                        if pending && storage.flush().await.is_err() {
                            return;
                        }
                    }
                }
            }
        });
    }

    fn saved_through(&self, sequence: u64) {
        let saved = {
            let Ok(mut admitted) = self.admitted.lock() else { return };
            let count = admitted.iter().take_while(|admitted| admitted.through <= sequence).count();
            admitted.drain(..count).collect::<Vec<_>>()
        };
        let mut rows = 0;
        for admitted in &saved {
            rows += admitted.rows;
            let _ = self.publish(&admitted.execution, [(admitted.stream.as_str(), admitted.through)]);
        }
        if rows > 0 {
            self.tally.send_modify(|tally| tally.samples += rows);
        }
        self.changed.send_modify(|revision| *revision += 1);
    }

    fn admitted(&self, execution: &str, stream: &str, through: u64, rows: u64) -> Result<()> {
        let mut admitted = self.admitted.lock().map_err(|_| Error::Data("restart after the admitted sample lock failed"))?;
        // Admissions Interleave, so Each Takes Its Place by Position.
        let index = admitted.partition_point(|entry| entry.through <= through);
        admitted.insert(
            index,
            Admitted {
                through,
                execution: execution.into(),
                stream: stream.into(),
                rows,
            },
        );
        Ok(())
    }

    /// The Target of an Open Stream: Its Schema Is Registered by Its First Writer, the Published Schema or the Frozen Row's.
    async fn target(&self, execution: &str, stream: &str, published: Option<&graph::Schema>) -> Result<Arc<Target>> {
        let open: Option<bool> = self
            .reader()?
            .prepare_cached("SELECT closed=0 FROM streams WHERE execution=?1 AND stream=?2")?
            .query_row(params![execution, stream], |row| row.get(0))
            .optional()?;
        if open != Some(true) {
            return Err(Error::Data("open the execution stream before publishing samples"));
        }
        let key = (execution.to_owned(), stream.to_owned());
        if let Some(target) = self.targets.lock().map_err(|_| Error::Data("restart after the stream target lock failed"))?.get(&key) {
            return Ok(target.clone());
        }
        let codec = self.codec(&*self.reader()?, execution, stream)?;
        let schema_key = layout::key(stream, &codec)?;
        let storage = self.storage()?;
        let schema = match storage.lookup_schema(&schema_key).await {
            Ok(registered) => registered.schema,
            Err(_) => {
                let schema = match published {
                    Some(schema) => schema.clone(),
                    None => {
                        Dynamic::schema(&codec.descriptor).map_err(|source| Error::Invalid(format!("Register Stream Row: {source}")))?
                    }
                };
                // Batches Validate Against the Saved Schema, So Save Its Registration Now.
                let registered = storage.write_schema(schema_key.clone(), schema.clone()).await?;
                storage.flush_until(&registered).await?;
                Arc::new(schema)
            }
        };
        let payload = DataType::Struct(harmos_query::source::payload_fields(&schema)?);
        let target = Arc::new(Target { key: schema_key, schema, payload });
        self.targets.lock().map_err(|_| Error::Data("restart after the stream target lock failed"))?.insert(key, target.clone());
        Ok(target)
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// One Append's Columns: Storage Metadata, Then the Values Under the Stream's Row.
fn columns(stream: &str, scope: &Identifier, sequence: u64, times: &[i64], values: ArrayRef) -> Result<RecordBatch> {
    let count = times.len();
    let text = |value: &str| Arc::new(StringArray::from_iter_values(std::iter::repeat_n(value, count))) as ArrayRef;
    let time = DataType::Timestamp(TimeUnit::Nanosecond, Some("UTC".into()));
    let metadata = StructArray::try_new(
        Fields::from(vec![
            Field::new("sequence", DataType::UInt64, false),
            Field::new("item", DataType::Utf8, false),
            Field::new("scope", DataType::Utf8, true),
            Field::new("stream", DataType::Utf8, false),
            Field::new("source_time", time, true),
        ]),
        vec![
            Arc::new(UInt64Array::from_iter_values(sequence..sequence + count as u64)),
            text(stream),
            text(scope.as_str()),
            text(stream),
            Arc::new(TimestampNanosecondArray::from(times.to_vec()).with_timezone("UTC")),
        ],
        None,
    )?;
    let schema = Schema::new(vec![
        Field::new("_storage", metadata.data_type().clone(), false),
        Field::new("payload", values.data_type().clone(), false),
    ]);
    Ok(RecordBatch::try_new(Arc::new(schema), vec![Arc::new(metadata), values])?)
}

fn identifier(value: &str) -> Result<Identifier> {
    Identifier::new(value).map_err(|_| Error::Data("name streams with storage identifiers"))
}

fn time(source_ns: i64) -> SystemTime {
    if source_ns >= 0 {
        UNIX_EPOCH + Duration::from_nanos(source_ns as u64)
    } else {
        UNIX_EPOCH - Duration::from_nanos(source_ns.unsigned_abs())
    }
}

/* === Tests === */
