/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

#[cfg(test)]
mod burst;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

// Third Party Imports
use harmos_domain::schema::graph;
use harmos_protocol::model::Declarations;
use harmos_runtime::BackendFailure;
use harmos_runtime::operations::OperationOutcome;
use harmos_runtime::operations::middleware::{AttemptObservation, Enter, Invocation, Middleware, Observation};
use harmos_runtime::streams::{Definition, Gap, PublicationRow};
use harmos_runtime::{
    clock::{self, Controller},
    storage::{Batch, Cursor, StreamConsumer},
};
use prost_types::Timestamp;
use serde_json::Value;
use tokio::sync::watch::{self, Sender};

// Local Imports
use crate::services::composition::Application;
use crate::{Error, SchedulerClock, clock::PausedSource};
use dokime_operations::{Clock, Resources, Result};
use dokime_storage::{Evidence, Store};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub(crate) struct ExecutionTime {
    pub clock: clock::Clock,
    /// Holds the Run's Clock While It Is Paused.
    pub pause: PausedSource,
    pub sleeping: Sender<BTreeSet<u64>>,
}

pub(crate) struct Samples {
    pub store: Store,
    pub cursor: Cursor,
    pub failures: Arc<Mutex<HashMap<String, String>>>,
    pub scopes: Arc<Mutex<HashMap<String, SampleScope>>>,
}

/// The Storage Side of One Delivery, Moved Off the Async Delivery Task.
struct Intake {
    store: Store,
    failures: Arc<Mutex<HashMap<String, String>>>,
    scopes: Arc<Mutex<HashMap<String, SampleScope>>>,
}

pub(crate) struct SampleScope {
    streams: HashMap<String, SampleRow>,
}
struct SampleRow {
    /// Interval Streams Publish `harmos.batch` Rows of Columns; Device Streams Publish One Row per Sample.
    interval: bool,
    sequence: u64,
}

/// One Stream's Share of a Delivery, in Publication Order.
enum Work<'a> {
    Rows {
        schema: &'a graph::Schema,
        sequence: u64,
        rows: Vec<(i64, Vec<u8>)>,
    },
    /// Consecutive Interval Batch Rows, Admitted as One Append.
    Intervals(Vec<&'a [u8]>),
}

pub(crate) struct Timing;

pub(crate) struct Attempts {
    started: AtomicBool,
    start_ns: Mutex<i64>,
}

impl Attempts {
    pub fn new(start_ns: i64) -> Self {
        Self {
            started: AtomicBool::new(false),
            start_ns: Mutex::new(start_ns),
        }
    }
    async fn start(&self, resources: &Resources) -> Result<()> {
        if !self.started.swap(true, Ordering::SeqCst) {
            let at = *self.start_ns.lock().expect("attempt clock lock is healthy");
            resources.evidence("attempt:start", Vec::new(), Some(at)).await?;
        }
        Ok(())
    }
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Middleware for Timing {
    fn enter<'a>(&'a self, invocation: &'a mut Invocation) -> Enter<'a> {
        Box::pin(async move {
            if let Some(attempts) = invocation.context().get::<Arc<Attempts>>().cloned()
                && let Some(resources) = invocation.context().get::<Resources>().cloned()
            {
                attempts
                    .start(&resources)
                    .await
                    .map_err(|source| harmos_runtime::Error::backend("Record Invocation Attempt", BackendFailure::Permanent, source))?;
            }
            if invocation.operation().id.as_str() == "harmos.plugin.v1.Time/Sleep"
                && let Some(time) = invocation.context().get::<Arc<ExecutionTime>>()
            {
                time.sleeping.send_modify(|active| {
                    active.insert(invocation.id().value());
                });
            }
            Ok(())
        })
    }
    fn attempt<'a>(&'a self, invocation: &'a Invocation, observation: AttemptObservation) -> Enter<'a> {
        Box::pin(async move {
            if let Some(attempts) = invocation.context().get::<Arc<Attempts>>()
                && let Some(resources) = invocation.context().get::<Resources>().cloned()
                && invocation.operation().id.as_str() == resources.operation
            {
                resources.attempt.store(observation.attempt as u32 + 1, Ordering::SeqCst);
                attempts
                    .start(&resources)
                    .await
                    .map_err(|source| harmos_runtime::Error::backend("Record Invocation Attempt", BackendFailure::Permanent, source))?;
                let kind = if observation.outcome == OperationOutcome::Succeeded { "attempt:succeeded" } else { "attempt:failed" };
                resources
                    .evidence(kind, Vec::new(), None)
                    .await
                    .map_err(|source| harmos_runtime::Error::backend("Record Invocation Attempt", BackendFailure::Permanent, source))?;
                *attempts.start_ns.lock().expect("attempt clock lock is healthy") = resources.clock.now_ns();
                resources.attempt.store(observation.attempt as u32 + 2, Ordering::SeqCst);
                attempts.started.store(false, Ordering::SeqCst);
            }
            if invocation.operation().id.as_str() == "harmos.plugin.v1.Time/Sleep"
                && let Some(time) = invocation.context().get::<Arc<ExecutionTime>>()
            {
                time.sleeping.send_modify(|active| {
                    active.remove(&invocation.id().value());
                });
            }
            Ok(())
        })
    }
    fn observe(&self, invocation: &Invocation, _: Observation) {
        if invocation.operation().id.as_str() == "harmos.plugin.v1.Time/Sleep"
            && let Some(time) = invocation.context().get::<Arc<ExecutionTime>>()
        {
            time.sleeping.send_modify(|active| {
                active.remove(&invocation.id().value());
            });
        }
    }
}

impl ExecutionTime {
    pub fn open(source: &dyn SchedulerClock) -> (Arc<Self>, Option<Controller>) {
        let (inner, controller) = source.execution_clock();
        let pause = PausedSource::new(inner);
        (
            Arc::new(Self {
                clock: clock::Clock::with_clock(pause.clone()),
                pause,
                sleeping: watch::channel(BTreeSet::new()).0,
            }),
            controller,
        )
    }
}

impl Clock for ExecutionTime {
    fn now_ns(&self) -> i64 {
        self.clock
            .date()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|value| value.as_nanos() as i64)
            .unwrap_or_else(|value| -(value.duration().as_nanos() as i64))
    }
}

impl StreamConsumer<Application> for Samples {
    fn resume(&self) -> Cursor {
        self.cursor
    }
    async fn drain(&mut self, batch: Batch<Application>) -> Cursor {
        let reaches = batch.reaches();
        let intake = Intake {
            store: self.store.clone(),
            failures: self.failures.clone(),
            scopes: self.scopes.clone(),
        };
        intake.drain(&batch).await;
        self.cursor = reaches;
        self.cursor
    }
}

impl SampleScope {
    pub fn captures(&self, stream: &str) -> bool {
        self.streams.contains_key(stream)
    }

    pub fn new(catalog: &Declarations, streams: &[String]) -> crate::Result<Self> {
        let mut selected = HashMap::new();
        for stream in streams {
            let declaration = catalog
                .streams
                .iter()
                .find(|declaration| declaration.id == *stream)
                .ok_or_else(|| Error::Invalid(format!("Open Sample Scope: Declare Stream {stream}")))?;
            let interval =
                declaration.collection.is_empty() && (declaration.interval.is_some() || !declaration.interval_setting.is_empty());
            selected.insert(stream.clone(), SampleRow { interval, sequence: 0 });
        }
        Ok(Self { streams: selected })
    }
}

impl Intake {
    /// Admit a Delivery's Samples and the Window Gaps Each Execution Records as Evidence.
    async fn drain(&self, batch: &Batch<Application>) {
        // A Delivery That Lost Rows Before Storage Read Them Fails Every Execution Sampling That Stream.
        for definition in batch.incomplete() {
            let scopes = self.scopes.lock().expect("sample scope lock is healthy");
            let mut failures = self.failures.lock().expect("sample failure lock is healthy");
            for (execution, _) in scopes.iter().filter(|(_, scope)| scope.streams.contains_key(definition.id())) {
                let action = format!(
                    "Ingest Execution Samples: Stream {} Lost Rows Before Storage Read Them; Shorten Its Window or Lower Its Rate, Then \
                     Rerun the Execution",
                    definition.id()
                );
                tracing::error!(%execution, %action, "Ingest Execution Samples");
                failures.insert(execution.clone(), action);
            }
        }
        let mut gapped = Vec::new();
        let mut work = BTreeMap::<(String, String), Vec<Work<'_>>>::new();
        for (definition, _, publication) in batch.publications() {
            let result = self.ingest(definition, publication.value.row(), publication.value.gaps(), &mut gapped, &mut work);
            if let Err(source) = result {
                let scope = publication
                    .value
                    .context()
                    .and_then(|context| serde_json::from_str::<Value>(context).ok())
                    .and_then(|context| context["scope"].as_str().map(str::to_owned));
                if let Some(scope) = scope {
                    self.fail(&scope, format!("Ingest Execution Samples: Stream {}: {source}; Rerun the Execution", definition.id()));
                }
                tracing::error!(%source, "Ingest Execution Samples");
            }
        }
        self.admit(work, gapped).await;
    }

    /// Admit Each Stream's Work in Order, Then the Gaps.
    async fn admit(&self, work: BTreeMap<(String, String), Vec<Work<'_>>>, gapped: Vec<(String, Evidence)>) {
        for ((execution, stream), work) in work {
            for work in work {
                let admitted = match work {
                    Work::Rows { schema, sequence, rows } => self.store.append_rows(&execution, &stream, schema, sequence, rows).await,
                    Work::Intervals(payloads) => {
                        let sequence = self.sequence(&execution, &stream) + 1;
                        match self.store.append_intervals(&execution, &stream, &payloads, sequence).await {
                            Ok(count) => {
                                self.advance(&execution, &stream, count);
                                Ok(())
                            }
                            Err(error) => Err(error),
                        }
                    }
                };
                if let Err(source) = admitted {
                    tracing::error!(%execution, %stream, %source, "Ingest Execution Samples");
                    self.fail(&execution, format!("Ingest Execution Samples: Stream {stream}: {source}; Rerun the Execution"));
                }
            }
        }
        for (execution, gap) in gapped {
            if let Err(error) = self.store.append(&execution, gap).await {
                tracing::error!(%execution, %error, "Record Stream Gap");
                self.fail(&execution, format!("Ingest Execution Samples: Record a Stream Gap: {error}; Rerun the Execution"));
            }
        }
    }

    fn fail(&self, execution: &str, action: String) {
        self.failures.lock().expect("sample failure lock is healthy").insert(execution.to_owned(), action);
    }

    fn sequence(&self, execution: &str, stream: &str) -> u64 {
        let scopes = self.scopes.lock().expect("sample scope lock is healthy");
        scopes.get(execution).and_then(|scope| scope.streams.get(stream)).map_or(0, |row| row.sequence)
    }

    fn advance(&self, execution: &str, stream: &str, count: u64) {
        let mut scopes = self.scopes.lock().expect("sample scope lock is healthy");
        if let Some(row) = scopes.get_mut(execution).and_then(|scope| scope.streams.get_mut(stream)) {
            row.sequence += count;
        }
    }

    /// Sort One Publication Into Its Stream's Work, Numbering Device Rows as They Arrive.
    fn ingest<'a>(
        &self, definition: &'a Definition, publication: &'a PublicationRow, gaps: &[Gap], gapped: &mut Vec<(String, Evidence)>,
        work: &mut BTreeMap<(String, String), Vec<Work<'a>>>,
    ) -> crate::Result<()> {
        let Some(context) = &publication.context else { return Ok(()) };
        let context: Value = serde_json::from_str(context).map_err(|source| Error::Invalid(format!("Ingest Sample Scope: {source}")))?;
        let Some(execution) = context["scope"].as_str() else { return Ok(()) };
        let mut scopes = self.scopes.lock().map_err(|source| Error::Invalid(format!("Ingest Sample Scope: {source}")))?;
        let scope = scopes.get_mut(execution).ok_or_else(|| Error::Invalid("Ingest Sample Scope: Retain Its Execution Binding".into()))?;
        let Some(stream) = scope.streams.get_mut(definition.id()) else { return Ok(()) };
        for gap in gaps {
            let [start_ns, end_ns] = [gap.time.start, gap.time.end].map(|time| {
                let time = Timestamp::from(time);
                time.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(time.nanos))
            });
            let payload = serde_json::json!({"stream": definition.id(), "missed": gap.missed, "start_ns": start_ns, "end_ns": end_ns});
            gapped.push((
                execution.to_owned(),
                Evidence {
                    kind: "streams:gap".into(),
                    source_ns: start_ns,
                    receipt_ns: publication.published_unix_micros.unwrap_or_default().saturating_mul(1000),
                    payload: payload.to_string().into_bytes(),
                    ..Default::default()
                },
            ));
        }
        let queue = work.entry((execution.to_owned(), definition.id().to_owned())).or_default();
        if stream.interval {
            // One Batch Row Holds Consecutive Samples; Storage Expands a Run of Them Column by Column.
            match queue.last_mut() {
                Some(Work::Intervals(payloads)) => payloads.push(&publication.payload),
                _ => queue.push(Work::Intervals(vec![&publication.payload])),
            }
            return Ok(());
        }
        let receipt_ns = publication.published_unix_micros.unwrap_or_default().saturating_mul(1000);
        let source_ns = context
            .get("source_time")
            .map(|at| at["seconds"].as_i64().unwrap_or_default().saturating_mul(1_000_000_000) + at["nanos"].as_i64().unwrap_or_default())
            .unwrap_or(receipt_ns);
        stream.sequence += 1;
        match queue.last_mut() {
            Some(Work::Rows { rows, .. }) => rows.push((source_ns, publication.payload.clone())),
            _ => queue.push(Work::Rows {
                schema: definition.schema(),
                sequence: stream.sequence,
                rows: vec![(source_ns, publication.payload.clone())],
            }),
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{Declarations, Definition, ExecutionTime, Intake, PublicationRow, SampleScope, Store, Timing};
    use crate::ControlledClock;
    use dokime_protocol::model::{Import, Origin, origin};
    use dokime_storage::Execution;
    use harmos_domain::schema::Cardinality;
    use harmos_domain::schema::graph::{Field, Kind, Schema};
    use harmos_domain::schema::json::JsonCodec;
    use harmos_operations::facilities::{TimeGet, TimeSleep};
    use harmos_protocol::host::{TimeGetRequest, TimeSleepRequest};
    use harmos_protocol::model::StreamDeclaration;
    use harmos_runtime::operations::{self, CallContext};
    use harmos_runtime::state::Never;
    use harmos_runtime::{Application, Lifecycle, Runtime, Setup, Startup};
    use prost::Message;
    use std::collections::BTreeMap;
    use std::collections::HashMap;
    use std::convert::Infallible;
    use std::error::Error;
    use std::num::NonZeroUsize;
    use std::sync::Arc;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::sync::watch::error::RecvError;

    #[derive(dokime::Row)]
    #[dokime(package = "fixture")]
    struct Collected {
        value: u64,
    }

    struct Model;

    impl Lifecycle for Model {
        type Config = ();
        type Error = Infallible;
        type Context = Startup<Self>;

        async fn prepare(_: (), _: &mut Setup<Self>) -> Result<Self, Self::Error> {
            Ok(Self)
        }
    }

    impl Application for Model {
        type State = ();
        type Transaction = Never;
        type Record = ();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn collection_rows_retain_values_and_tick_times_in_execution_storage() -> Result<(), Box<dyn Error>> {
        // Open a Real Execution With an Interval Collection's Individual Row Contract.
        let root = tempfile::tempdir()?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        let catalog = Declarations {
            types: Some(<Collected as dokime::encoding::contract::Message>::types()),
            streams: vec![StreamDeclaration {
                id: "readings".into(),
                row: <Collected as dokime::encoding::contract::Message>::name(),
                interval: Some(prost_types::Duration { seconds: 1, nanos: 0 }),
                collection: "readings".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let execution = Execution {
            identifier: "execution".into(),
            cycle: "cycle".into(),
            origin: Some(Origin {
                kind: Some(origin::Kind::Import(Import::default())),
            }),
            catalog: catalog.encode_to_vec(),
            ..Default::default()
        };
        store.create(&execution)?;
        store.open_stream("execution", "readings")?;
        let scope = SampleScope::new(&catalog, &["readings".into()])?;
        let intake = Intake {
            store: store.clone(),
            scopes: Arc::new(Mutex::new(HashMap::from([("execution".into(), scope)]))),
            failures: Arc::new(Mutex::new(HashMap::new())),
        };

        // Deliver Native Rows From Two Ticks, With Deterministic Source and Receipt Times.
        let schema = Schema {
            root: 0,
            definitions: vec![vec![Field {
                name: "value".into(),
                tag: 1,
                kind: Kind::U64,
                cardinality: Cardinality::Required,
            }]],
            representations: Default::default(),
        };
        let definition = Definition::declared::<PublicationRow>("readings", schema, 8)?.publication("fixture");
        let schema = definition.schema();
        let codec = JsonCodec::new(schema.view(schema.root)?, &Default::default())?;
        let publications = [13_u64, 21]
            .into_iter()
            .enumerate()
            .map(|(index, value)| {
                Ok(PublicationRow {
                    payload: codec.encode(&serde_json::json!({"value": value}))?,
                    published_unix_micros: Some(10 + index as i64 * 1_000_000),
                    context: Some(serde_json::json!({"scope": "execution", "source_time": {"seconds": index, "nanos": 100}}).to_string()),
                })
            })
            .collect::<Result<Vec<_>, Box<dyn Error>>>()?;
        let (mut gapped, mut work) = (Vec::new(), BTreeMap::new());
        for publication in &publications {
            intake.ingest(&definition, publication, &[], &mut gapped, &mut work)?;
        }

        // Read the Stored Protobuf Rows and Their Exact Tick Times, Without Batch Expansion.
        intake.admit(work, gapped).await;
        assert!(intake.failures.lock().unwrap().is_empty());
        store.flush().await?;
        let through = store.cut("execution")?.frontier;
        let saved = store.sample_page("execution", "readings", 0, through, NonZeroUsize::new(4).unwrap())?;
        let mut observed = Vec::new();
        for row in saved {
            observed.push((row.sequence, row.source_ns, row.receipt_ns, Collected::decode(row.row.as_slice())?.value));
        }
        assert_eq!(observed, [(1, 100, 100, 13), (2, 1_000_000_100, 1_000_000_100, 21)]);
        Ok(())
    }

    #[tokio::test]
    async fn plugin_clock_facilities_advance_virtual_execution_time() -> Result<(), Box<dyn Error>> {
        // Assemble a Virtual Execution Clock and Its Actual Timing Middleware.
        let (time, controller) = ExecutionTime::open(&ControlledClock::new(7_000_000_000));
        let controller = controller.unwrap();
        let runtime = Runtime::<Model>::start_with((), (), |setup| {
            setup.settings().clock(time.clock.clone()).operation_middleware(Arc::new(Timing));
            setup.settings().operation_settings(operations::Settings {
                preparation_bytes: Some(NonZeroUsize::new(4 * 1024 * 1024).unwrap()),
                ..Default::default()
            });
        })
        .await?;
        let mut context = CallContext::default();
        context.insert(time.clone())?;
        let operations = runtime.operations.with_context(context);
        let before = operations.call_protobuf::<TimeGet>(TimeGetRequest {}).await?.now.unwrap();
        let mut sleeping = time.sleeping.subscribe();

        // Advance Only When the Plugin Sleep Has Entered the Execution's Sleeping Set.
        let duration = Duration::from_secs(2);
        let sleep = operations.call_protobuf::<TimeSleep>(TimeSleepRequest { duration: Some(duration.try_into()?) });
        let advance = async {
            while sleeping.borrow_and_update().is_empty() {
                sleeping.changed().await?;
            }
            controller.advance_by(duration).await;
            Ok::<(), RecvError>(())
        };
        let (slept, advanced) = tokio::join!(sleep, advance);
        slept?;
        advanced?;

        // Read the Same Plugin Clock and Prove Settlement Removed the Sleeping Invocation.
        let after = operations.call_protobuf::<TimeGet>(TimeGetRequest {}).await?.now.unwrap();
        assert_eq!(after.seconds - before.seconds, duration.as_secs() as i64);
        assert_eq!(after.nanos, before.nanos);
        assert!(time.sleeping.borrow().is_empty());
        runtime.stop().await?;
        Ok(())
    }
}
