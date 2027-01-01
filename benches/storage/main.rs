/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Arrow Storage and Telemetry Measurements

/* === Modules === */

mod live;
mod publication;
mod reports;
mod seal;
mod shared;
mod windows;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;
use std::env;
use std::f64::consts::TAU;
use std::hint::black_box;
use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::time::Instant;

// Third Party Imports
use criterion::BenchmarkId;
use criterion::Criterion;
use criterion::SamplingMode;
use criterion::Throughput;
use harmos_protocol::model::Declarations;
use prost::Message;
use prost_types::DescriptorProto;
use prost_types::FieldDescriptorProto;
use prost_types::FileDescriptorProto;
use prost_types::FileDescriptorSet;
use prost_types::Timestamp;
use prost_types::field_descriptor_proto::Label;
use prost_types::field_descriptor_proto::Type;
use tempfile::TempDir;
use tokio::runtime::{Builder, Runtime};
use tracing::{Id, Subscriber, span::Attributes};
use tracing_subscriber::{Layer, layer::Context, layer::SubscriberExt, registry::LookupSpan};

// Local Imports
use dokime::Aggregate;
use dokime::AggregateExpression;
use dokime::Card;
use dokime::DataExpression;
use dokime::Document;
use dokime::Downsample;
use dokime::EvidenceScope;
use dokime::FieldReference;
use dokime::Import;
use dokime::Metadata;
use dokime::Origin;
use dokime::Summary;
use dokime::SummaryTile;
use dokime::Termination;
use dokime::model::Section;
use dokime_client_internal::ExecutionOutcome;
use dokime_operations::host::documents::current::Run;
use dokime_operations::host::documents::{expansion, plot};
use dokime_operations::host::plots::snapshots::list;
use dokime_protocol::documents::{TimeSeries, Trace};
use dokime_protocol::model::card::Body;
use dokime_protocol::model::data_expression;
use dokime_protocol::model::origin;
use dokime_storage::Attached;
use dokime_storage::BatchSelection;
use dokime_storage::Execution;
use dokime_storage::NumericWindow;
use dokime_storage::Sample;
use dokime_storage::Store;
use harmos_protocol::model::StreamDeclaration;
use harmos_storage::bench_support::{TrackingAllocator, report};

/* === Constants === */

const DAYS: u64 = 3;
const PLOTS: usize = 30;
const DOCUMENT_ROWS: [usize; 3] = [307_200, 1_536_000, 3_072_000];
const QUERY_ROWS: usize = 1_000_000;
const WRITE_ROWS: usize = 1_024;
const CLOSE_ROWS: usize = 65_536;
const EXPORT_ROWS: usize = 16_384;
const INGEST_ROWS: usize = 1_000_000;
const INGEST_BATCH: usize = 4_096;
/// Read Through Every Saved Position; Sample Positions Follow the Store's Global Sequence.
const THROUGH: u64 = 1 << 62;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, PartialEq, Message)]
struct Row {
    #[prost(double, tag = "1")]
    value: f64,

    #[prost(string, tag = "2")]
    timestamp: String,
}

#[derive(Clone, PartialEq, Message)]
struct IngestRow {
    #[prost(uint32, tag = "1")]
    phase: u32,

    #[prost(uint64, tag = "2")]
    ordinal: u64,

    #[prost(double, tag = "3")]
    value: f64,
}

struct Fixture {
    store: Store,
    _attached: Attached,
    root: TempDir,
}
struct DocumentFixture {
    document: Document,
    _fixture: Fixture,
    rows: usize,
    plots: usize,
}

#[derive(Clone, Default)]
struct StageTimes(Arc<Mutex<BTreeMap<&'static str, (Duration, usize)>>>);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl<S: Subscriber + for<'a> LookupSpan<'a>> Layer<S> for StageTimes {
    fn on_new_span(&self, attributes: &Attributes<'_>, id: &Id, context: Context<'_, S>) {
        if attributes.metadata().name().starts_with("plot.") {
            context.span(id).unwrap().extensions_mut().insert(Instant::now());
        }
    }

    fn on_close(&self, id: Id, context: Context<'_, S>) {
        let span = context.span(&id).unwrap();
        if let Some(started) = span.extensions().get::<Instant>() {
            let mut stages = self.0.lock().unwrap();
            let stage = stages.entry(span.name()).or_default();
            stage.0 += started.elapsed();
            stage.1 += 1;
        }
    }
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let (store, _attached) = wait(Store::open_attached(root.path())).unwrap();
        store.create(&definition()).unwrap();
        store.open_stream("execution", "readings").unwrap();
        Self { store, _attached, root }
    }
    fn populated(count: usize) -> Self {
        let fixture = Self::new();
        for first in (0..count).step_by(WRITE_ROWS) {
            wait(fixture.store.append_samples("execution", &samples(first, (count - first).min(WRITE_ROWS)))).unwrap();
        }
        wait(fixture.store.flush()).unwrap();
        fixture
    }
    fn ingestion() -> Self {
        let root = tempfile::tempdir().unwrap();
        let (store, _attached) = wait(Store::open_attached(root.path())).unwrap();
        let mut execution = definition();
        let mut catalog = Declarations::decode(execution.catalog.as_slice()).unwrap();
        catalog.types.as_mut().unwrap().file[0].message_type[0].field =
            [("phase", Type::Uint32), ("ordinal", Type::Uint64), ("value", Type::Double)]
                .into_iter()
                .enumerate()
                .map(|(index, (name, kind))| FieldDescriptorProto {
                    name: Some(name.into()),
                    number: Some(index as i32 + 1),
                    label: Some(Label::Optional as i32),
                    r#type: Some(kind as i32),
                    ..Default::default()
                })
                .collect();
        catalog.streams[0].id = "samples".into();
        execution.catalog = catalog.encode_to_vec();
        store.create(&execution).unwrap();
        store.open_stream("execution", "samples").unwrap();
        Self { store, _attached, root }
    }
    fn seal(&self) {
        self.store.close_streams("execution").unwrap();
        wait(self.store.close("execution", Termination::Completed, ExecutionOutcome::default())).unwrap();
        self.store.seal("execution", Default::default()).unwrap();
    }
}
impl DocumentFixture {
    fn new(rows: usize, plots: usize, median: bool) -> Self {
        let fixture = Fixture::new();
        let mut execution = definition();
        let mut catalog = Declarations::decode(execution.catalog.as_slice()).unwrap();
        let base = catalog.streams.remove(0);
        catalog.streams = (0..plots)
            .map(|i| {
                let mut stream = base.clone();
                stream.id = format!("signal.{i}");
                stream
            })
            .collect();
        execution.identifier = "document".into();
        execution.catalog = catalog.encode_to_vec();
        fixture.store.create(&execution).unwrap();
        let per_plot = rows / plots;
        for plot in 0..plots {
            let stream = format!("signal.{plot}");
            fixture.store.open_stream("document", &stream).unwrap();
            for first in (0..per_plot).step_by(2000) {
                let mut batch = samples(first, (per_plot - first).min(2000));
                for (offset, sample) in batch.iter_mut().enumerate() {
                    let index = first + offset;
                    sample.stream = stream.clone();
                    sample.source_ns =
                        1_788_220_800_000_000_000 + ((index as u128 * DAYS as u128 * 86_400_000_000_000) / (per_plot - 1) as u128) as i64;
                    sample.row = Row {
                        value: waveform(index + plot),
                        timestamp: timestamp(sample.source_ns),
                    }
                    .encode_to_vec();
                }
                wait(fixture.store.append_samples("document", &batch)).unwrap();
            }
        }
        wait(fixture.store.flush()).unwrap();
        let mut cards = (0..plots)
            .map(|i| Card {
                body: Some(Body::Plot(
                    TimeSeries {
                        y: vec![Trace::from(FieldReference::new(format!("signal.{i}")).field("value"))],
                        ..Default::default()
                    }
                    .into(),
                )),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        let kinds = [Aggregate::Count, Aggregate::Min, Aggregate::Max, Aggregate::Mean, Aggregate::Rms]
            .into_iter()
            .chain(median.then_some(Aggregate::Median));
        let tiles = kinds
            .map(|kind| SummaryTile {
                metadata: Some(Metadata {
                    identifier: format!("{kind:?}"),
                    label: format!("{kind:?}"),
                    ..Default::default()
                }),
                value: Some(aggregate("signal.0", kind)),
                ..Default::default()
            })
            .collect();
        cards.insert(
            0,
            Card {
                body: Some(Body::Summary(Summary { tiles })),
                ..Default::default()
            },
        );
        let document = Document {
            sections: vec![Section { cards, ..Default::default() }],
            ..Default::default()
        };
        Self { document, _fixture: fixture, rows, plots }
    }
    fn query(&self, store: &Store, executor: &Runtime) {
        // Query Document Values and Batched Plot Payloads Without Rendering or File Output.
        let run = Run {
            cut: store.cut("document").unwrap(),
            label: "Run 1".into(),
        };
        let cut = &run.cut;
        let (reader, _cancellation) = store.read_session().unwrap();
        let expansion = expansion::expand(&reader, &[cut], &self.document, 0, 256).unwrap();
        assert!(expansion.next.is_none());
        let scope = EvidenceScope {
            execution_id: Some("document".into()),
            cycle_id: Some("cycle".into()),
            ..Default::default()
        };
        let mut requests = Vec::new();
        for section in &expansion.document.sections {
            for card in &section.cards {
                match card.body.as_ref().unwrap() {
                    Body::Summary(summary) => {
                        for tile in &summary.tiles {
                            black_box(reader.document_value(cut, tile.value.as_ref().unwrap()).unwrap());
                        }
                    }
                    Body::Plot(plot) => {
                        let mut request = plot::request(plot, scope.clone()).unwrap();
                        request.max_points = Some(1500);
                        requests.push(request);
                        black_box(plot::presentation(&reader, &[&run], plot).unwrap());
                    }
                    _ => unreachable!("declared benchmark cards"),
                }
            }
        }
        let envelopes = executor.block_on(list::snapshots_at(&reader, cut, requests, 1500, 0, "v1")).unwrap();
        assert_eq!(envelopes.len(), self.plots);
        for envelope in envelopes {
            assert_eq!(envelope.payload.as_ref().unwrap().series[0].raw_points, (self.rows / self.plots) as u64);
            black_box(envelope);
        }
        black_box(expansion.document);
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn definition() -> Execution {
    let fields = [("value", Type::Double), ("timestamp", Type::String)]
        .into_iter()
        .enumerate()
        .map(|(index, (name, kind))| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(index as i32 + 1),
            label: Some(Label::Optional as i32),
            r#type: Some(kind as i32),
            ..Default::default()
        })
        .collect();
    let types = FileDescriptorSet {
        file: vec![FileDescriptorProto {
            name: Some("benchmark.proto".into()),
            package: Some("benchmark".into()),
            syntax: Some("proto3".into()),
            message_type: vec![DescriptorProto {
                name: Some("Row".into()),
                field: fields,
                ..Default::default()
            }],
            ..Default::default()
        }],
    };
    Execution {
        identifier: "execution".into(),
        cycle: "cycle".into(),
        origin: Some(Origin {
            kind: Some(origin::Kind::Import(Import::default())),
        }),
        catalog: Declarations {
            types: Some(types),
            streams: vec![StreamDeclaration {
                id: "readings".into(),
                row: "benchmark.Row".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
        .encode_to_vec(),
        ..Default::default()
    }
}
fn timestamp(at: i64) -> String {
    Timestamp {
        seconds: at.div_euclid(1_000_000_000),
        nanos: at.rem_euclid(1_000_000_000) as i32,
    }
    .to_string()
}
fn waveform(index: usize) -> f64 {
    let index = index % 192;
    let ordinal = index / 3;
    let phase = index % 3;
    12.0 * (TAU * ordinal as f64 / 64.0 - TAU * phase as f64 / 3.0).sin()
}
fn samples(first: usize, count: usize) -> Vec<Sample> {
    (0..count)
        .map(|i| {
            let source_ns = 1_788_220_800_000_000_000 + (first + i) as i64 * 1_000_000;
            Sample {
                sequence: (first + i) as u64,
                source_ns,
                receipt_ns: source_ns,
                stream: "readings".into(),
                row: Row {
                    value: (i % WRITE_ROWS) as f64,
                    timestamp: timestamp(source_ns),
                }
                .encode_to_vec(),
                ..Default::default()
            }
        })
        .collect()
}
fn window(count: u64) -> NumericWindow<'static> {
    NumericWindow {
        execution: "execution",
        stream: "readings",
        field: "value",
        after: 0,
        through: THROUGH,
        start_ns: 1_788_220_800_000_000_000 - 86_400_000_000_000,
        end_ns: 1_788_220_800_000_000_000 + count as i64 * 1_000_000,
        bins: NonZeroUsize::new(1500).unwrap(),
        steady: false,
    }
}
fn aggregate(stream: &str, kind: Aggregate) -> DataExpression {
    DataExpression {
        kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
            kind: kind as i32,
            input: Some(Box::new(DataExpression {
                kind: Some(data_expression::Kind::Stream(FieldReference {
                    identifier: stream.into(),
                    field: "value".into(),
                })),
                ..Default::default()
            })),
            ..Default::default()
        }))),
        ..Default::default()
    }
}
#[global_allocator]
static ALLOCATOR: TrackingAllocator = TrackingAllocator;

fn main() {
    if env::var_os("HARMOS_LAUNCH_TOKEN").is_some() {
        if windows::selected() {
            windows::serve().unwrap();
        } else {
            publication::serve().unwrap();
        }
        return;
    }
    // The In-Process Hosts Run on the Product Host's Multi-Thread Runtime Flavor.
    let executor = Builder::new_multi_thread().enable_all().build().unwrap();
    let _entered = executor.enter();
    let report_times = reports::Times::default();
    tracing::subscriber::set_global_default(tracing_subscriber::registry().with(report_times.clone())).unwrap();
    report::adapter("dokime");
    let filter = env::args().skip(1).find(|argument| !argument.starts_with('-'));
    if filter.as_deref() == Some("large-refresh") {
        live::large_refresh(&executor);
        return;
    }
    let shared = |group: &str| filter.as_deref().is_none_or(|filter| group.contains(filter) || filter.contains(group));
    if shared("workload") {
        shared::workload(&executor);
    }
    if shared("append") {
        shared::append(&executor);
    }
    if seal::selected() {
        seal::measure(&executor, &report_times);
        return;
    }
    if live::selected() {
        live::stages(&executor, &report_times);
        return;
    }
    let mut criterion = Criterion::default().configure_from_args();
    let mut live_group = criterion.benchmark_group("live_visibility");
    live_group.sample_size(10);
    live_group.sampling_mode(SamplingMode::Flat);
    boundary(
        "Live Visibility, 128 Streams at 1 kHz",
        "sixteen rows per stream per simulated render frame; one coalesced notification; admission to saved frontier; one flush",
    );
    live_group.throughput(Throughput::Elements(128 * 16));
    live_group.bench_function("Live Visibility, 128 Streams at 1 kHz", |benchmark| {
        benchmark.iter_custom(|iterations| {
            let fixture = Fixture::new();
            let mut execution = definition();
            let mut catalog = Declarations::decode(execution.catalog.as_slice()).unwrap();
            let declaration = catalog.streams.remove(0);
            catalog.streams = (0..128)
                .map(|index| StreamDeclaration {
                    id: format!("signal.{index}"),
                    ..declaration.clone()
                })
                .collect();
            execution.identifier = "live".into();
            execution.catalog = catalog.encode_to_vec();
            fixture.store.create(&execution).unwrap();
            let streams = catalog.streams.iter().map(|stream| stream.id.clone()).collect::<Vec<_>>();
            fixture.store.open_streams("live", &streams).unwrap();
            let mut changes = fixture.store.tally();
            let mut elapsed = Duration::ZERO;
            let mut notifications = 0;
            for frame in 0..iterations {
                let batches = streams
                    .iter()
                    .map(|stream| {
                        let mut batch = samples(frame as usize * 16, 16);
                        for sample in &mut batch {
                            sample.stream = stream.clone();
                            sample.source_ns = sample.sequence as i64 * 1_000_000;
                        }
                        batch
                    })
                    .collect::<Vec<_>>();
                let started = Instant::now();
                for batch in &batches {
                    wait(fixture.store.append_samples("live", batch)).unwrap();
                }
                if changes.has_changed().unwrap() {
                    changes.borrow_and_update();
                    notifications += 1;
                }
                wait(fixture.store.flush()).unwrap();
                let (reader, _cancellation) = fixture.store.read_session().unwrap();
                let through = reader.accepted_frontier("live").unwrap();
                for stream in &streams {
                    black_box(reader.sample_frontier("live", stream, 0, through).unwrap());
                }
                elapsed += started.elapsed();
                changes.borrow_and_update();
            }
            if env::var_os("DOKIME_BENCH_ONCE").is_some() {
                println!("Live Notifications | {notifications} | {iterations} frames | {} rows", iterations * 128 * 16);
            }
            report(elapsed, iterations)
        });
    });
    live_group.finish();
    let mut group = criterion.benchmark_group("storage");
    group.sample_size(10);
    group.sampling_mode(SamplingMode::Flat);
    let fixture = Fixture::new();
    let mut offset = 0;
    boundary(
        "Store Admission and Flush, 1,024 Rows",
        "warm open store; append_samples and flush, including file creation when absent; durable; row encoding excluded",
    );
    group.bench_function("store_admission_and_flush/1024", |b| {
        b.iter_custom(|iterations| {
            let mut elapsed = Duration::ZERO;
            for _ in 0..iterations {
                let rows = samples(offset, WRITE_ROWS);
                offset += WRITE_ROWS;
                let started = Instant::now();
                wait(fixture.store.append_samples("execution", black_box(&rows))).unwrap();
                wait(fixture.store.flush()).unwrap();
                elapsed += started.elapsed();
            }
            report(elapsed, iterations)
        })
    });
    let mut query = None;
    boundary("Window Preview, 1,000,000 Rows", "warm; persisted preview read and bounded points; read only");
    group.bench_function("window_preview_warm/1000000", |b| {
        let query = query.get_or_insert_with(|| Fixture::populated(QUERY_ROWS));
        b.iter(|| {
            let started = Instant::now();
            let (column, _, count) = query.store.time_series_window(window(QUERY_ROWS as u64)).unwrap();
            assert_eq!(count, QUERY_ROWS as u64);
            assert!(column.y.len() <= 1500);
            black_box(column);
            report(started.elapsed(), 1);
        })
    });
    for cold in [false, true] {
        let temperature = if cold { "cold" } else { "warm" };
        boundary(
            &format!("Window Full Scan LTTB, 1,000,000 Rows ({temperature})"),
            "sampled_time_series_window: preview summary, decode every selected numeric row and LTTB reduction to 1,500 points; read only; cold includes store open, OS cache uncontrolled",
        );
        group.bench_function(format!("window_full_scan_lttb_{temperature}/1000000"), |b| {
            let query = query.get_or_insert_with(|| Fixture::populated(QUERY_ROWS));
            black_box(query.store.sampled_time_series_window(window(QUERY_ROWS as u64), Downsample::Lttb, 1500).unwrap());
            b.iter_custom(|iterations| {
                let mut elapsed = Duration::ZERO;
                for _ in 0..iterations {
                    let started = Instant::now();
                    if cold {
                        let store = Store::open(query.root.path()).unwrap();
                        black_box(store.sampled_time_series_window(window(QUERY_ROWS as u64), Downsample::Lttb, 1500).unwrap());
                    } else {
                        black_box(query.store.sampled_time_series_window(window(QUERY_ROWS as u64), Downsample::Lttb, 1500).unwrap());
                    }
                    elapsed += started.elapsed();
                }
                report(elapsed, iterations)
            });
        });
    }
    boundary("Window Preview, 1,000,000 Rows (Cold)", "fresh store open and preview read; read only; OS cache uncontrolled");
    group.bench_function("window_preview_cold/1000000", |b| {
        let query = query.get_or_insert_with(|| Fixture::populated(QUERY_ROWS));
        b.iter(|| {
            let started = Instant::now();
            let store = Store::open(query.root.path()).unwrap();
            black_box(store.time_series_window(window(QUERY_ROWS as u64)).unwrap());
            report(started.elapsed(), 1);
        });
    });
    boundary(
        "Numeric Plot Cold Stages, 2,073,600 Rows",
        "fresh store and one read session; bounds, persisted preview with summary, exact statistics and RMS for one stream; OS cache uncontrolled",
    );
    group.bench_function("numeric_plot_cold_stages/2073600", |b| {
        let fixture = Fixture::populated(2_073_600);
        b.iter_custom(|iterations| {
            let mut elapsed = Duration::ZERO;
            for _ in 0..iterations {
                let started = Instant::now();
                let store = Store::open(fixture.root.path()).unwrap();
                let (reader, _cancellation) = store.read_session().unwrap();
                let opened = started.elapsed();
                let window = window(2_073_600);
                let stage = Instant::now();
                black_box(reader.numeric_bounds(window.execution, window.stream, window.field, window.through).unwrap());
                let bounds = stage.elapsed();
                let stage = Instant::now();
                black_box(reader.time_series_window(window).unwrap());
                let preview = stage.elapsed();
                let stage = Instant::now();
                let stages = StageTimes::default();
                let subscriber = tracing_subscriber::registry().with(stages.clone());
                tracing::subscriber::with_default(subscriber, || black_box(reader.numeric_statistics(&window).unwrap()));
                let statistics = stage.elapsed();
                let stage = Instant::now();
                black_box(reader.numeric_rms(&window).unwrap());
                let rms = stage.elapsed();
                elapsed += started.elapsed();
                if env::var_os("DOKIME_BENCH_ONCE").is_some() {
                    for (name, duration) in
                        [("store.open", opened), ("bounds", bounds), ("preview", preview), ("statistics", statistics), ("rms", rms)]
                    {
                        println!("Stage | {name} | {:.6} s", duration.as_secs_f64());
                    }
                    for (name, (duration, calls)) in stages.0.lock().unwrap().iter() {
                        println!("Stage | {name} | {:.6} s | {calls} calls", duration.as_secs_f64());
                    }
                    let stage = Instant::now();
                    black_box(reader.numeric_bins(window).unwrap());
                    println!("Reference | persisted bins only, excluded from total | {:.6} s", stage.elapsed().as_secs_f64());
                }
            }
            report(elapsed, iterations)
        });
    });
    boundary("Stream Finalize, 65,536 Rows", "warm; close_streams only; durable; population excluded");
    group.bench_function("stream_finalize/65536", |b| {
        b.iter_custom(|iterations| {
            let mut elapsed = Duration::ZERO;
            for _ in 0..iterations {
                let fixture = Fixture::populated(CLOSE_ROWS);
                let started = Instant::now();
                fixture.store.close_streams("execution").unwrap();
                elapsed += started.elapsed();
            }
            report(elapsed, iterations)
        })
    });
    let export = Fixture::populated(EXPORT_ROWS);
    export.seal();
    boundary("Minimal Archive in Memory, 16,384 Rows", "warm; write_execution_archive into Vec; no disk sync or report; not durable");
    group.bench_function("minimal_archive_in_memory/16384", |b| {
        b.iter(|| {
            let started = Instant::now();
            let mut bytes = Vec::new();
            export.store.write_execution_archive("execution", &mut bytes, Default::default()).unwrap();
            black_box(bytes);
            report(started.elapsed(), 1);
        })
    });
    group.throughput(Throughput::Elements(INGEST_ROWS as u64));
    for durable in [false, true] {
        boundary(
            if durable { "Store Ingest and Flush, 1,000,000 Rows" } else { "Store Ingest Admission, 1,000,000 Rows" },
            if durable {
                "fresh empty store; generate, encode, admit and flush; durable"
            } else {
                "fresh empty store; generate, encode and admit; the writer's own flushes included; final tail not durable"
            },
        );
        group.bench_function(BenchmarkId::new(if durable { "ingest_durable" } else { "ingest_accepted" }, INGEST_ROWS), |b| {
            b.iter_custom(|iterations| {
                let mut elapsed = Duration::ZERO;
                for _ in 0..iterations {
                    let fixture = Fixture::ingestion();
                    let started = Instant::now();
                    for first in (0..INGEST_ROWS).step_by(INGEST_BATCH) {
                        let samples = (first..INGEST_ROWS.min(first + INGEST_BATCH))
                            .map(|sequence| Sample {
                                sequence: sequence as u64,
                                source_ns: sequence as i64 * 1000,
                                receipt_ns: sequence as i64 * 1000,
                                stream: "samples".into(),
                                row: IngestRow {
                                    phase: 0,
                                    ordinal: sequence as u64,
                                    value: sequence as f64 * 0.000001,
                                }
                                .encode_to_vec(),
                                ..Default::default()
                            })
                            .collect::<Vec<_>>();
                        wait(fixture.store.append_samples("execution", &samples)).unwrap();
                    }
                    if durable {
                        wait(fixture.store.flush()).unwrap();
                    }
                    elapsed += started.elapsed();
                    wait(fixture.store.flush()).unwrap();
                    let mut rows = 0;
                    fixture
                        .store
                        .read_batches(
                            BatchSelection {
                                execution: "execution",
                                stream: "samples",
                                after: 0,
                                through: THROUGH,
                                start_ns: i64::MIN,
                                end_ns: i64::MAX,
                            },
                            &["phase".into(), "ordinal".into(), "value".into()],
                            |batch| {
                                rows += batch.num_rows();
                                Ok(true)
                            },
                        )
                        .unwrap();
                    assert_eq!(rows, INGEST_ROWS);
                }
                report(elapsed, iterations)
            })
        });
    }
    group.finish();
    let mut group = criterion.benchmark_group("telemetry");
    group.sample_size(10);
    group.sampling_mode(SamplingMode::Flat);
    for (rows, plots, median) in
        [(QUERY_ROWS, 1, true), (2_073_600, PLOTS, false)].into_iter().chain(DOCUMENT_ROWS.map(|rows| (rows, PLOTS, false)))
    {
        let mut document = None;
        for cold in [false, true] {
            let temperature = if cold { "cold" } else { "warm" };
            let name = if median { "median_and_plot" } else { "three_day_document_30_plots" };
            boundary(
                &format!("{name}, {rows} Rows ({temperature})"),
                "document expansion, five summary values (plus exact median when named), plot payloads at 1,500 points and presentation; no rendering; read only; cold includes fresh store open, OS cache uncontrolled",
            );
            group.bench_function(BenchmarkId::new(format!("{name}_{temperature}"), rows), |b| {
                let document = document.get_or_insert_with(|| DocumentFixture::new(rows, plots, median));
                document.query(&document._fixture.store, &executor);
                b.iter_custom(|iterations| {
                    let mut elapsed = Duration::ZERO;
                    for _ in 0..iterations {
                        let started = Instant::now();
                        if cold {
                            let opening = Instant::now();
                            let store = Store::open(document._fixture.root.path()).unwrap();
                            let opened = opening.elapsed();
                            let stages = StageTimes::default();
                            let subscriber = tracing_subscriber::registry().with(stages.clone());
                            tracing::subscriber::with_default(subscriber, || document.query(&store, &executor));
                            if env::var_os("DOKIME_BENCH_ONCE").is_some() {
                                println!("Stage | store.open | {:.6} s | 1 call", opened.as_secs_f64());
                                for (name, (duration, calls)) in stages.0.lock().unwrap().iter() {
                                    println!("Stage | {name} | {:.6} s | {calls} calls", duration.as_secs_f64());
                                }
                            }
                        } else {
                            document.query(&document._fixture.store, &executor);
                        }
                        elapsed += started.elapsed();
                    }
                    report(elapsed, iterations)
                });
            });
        }
        if rows == 3_072_000 {
            boundary(
                "Document Full Decode, 3,072,000 Rows",
                "warm; read_batches all fields of all 30 streams and consume every value and timestamp; no preview or rendering; read only",
            );
            group.bench_function("document_full_decode_warm/3072000", |b| {
                let document = document.get_or_insert_with(|| DocumentFixture::new(rows, plots, median));
                let streams = (0..plots).map(|index| format!("signal.{index}")).collect::<Vec<_>>();
                b.iter(|| {
                    let started = Instant::now();
                    full_decode(&document._fixture.store, "document", &streams, rows as u64);
                    report(started.elapsed(), 1);
                });
            });
        }
    }
    group.finish();
    reports::benchmark(&mut criterion, &executor, &report_times);
    live::benchmark(&mut criterion, &executor, &report_times);
    live::ingestion(&mut criterion);
    publication::benchmark(&mut criterion, &executor);
    windows::benchmark(&mut criterion, &executor);
    criterion.final_summary();
}

/// Wait for a Storage Future on the Benchmark Runtime Entered by `main`.
fn wait<F: Future>(future: F) -> F::Output {
    tokio::runtime::Handle::current().block_on(future)
}
fn boundary(case: &str, measured: &str) {
    println!("Boundary | {case} | {measured}");
}

fn report(elapsed: Duration, iterations: u64) -> Duration {
    if env::var_os("DOKIME_BENCH_ONCE").is_some() {
        println!("Measured | {:.6} ms | {iterations} iterations", elapsed.as_secs_f64() * 1000.0 / iterations as f64);
    }
    elapsed
}

fn full_decode(store: &Store, execution: &str, streams: &[String], through: u64) {
    let mut count = 0;
    for stream in streams {
        store
            .read_batches(
                BatchSelection {
                    execution,
                    stream,
                    after: 0,
                    through,
                    start_ns: i64::MIN,
                    end_ns: i64::MAX,
                },
                &[],
                |batch| {
                    let values = batch.column(1).to_data();
                    for field in values.child_data() {
                        for buffer in field.buffers() {
                            for byte in buffer.as_slice() {
                                black_box(*byte);
                            }
                        }
                    }
                    count += batch.num_rows();
                    Ok(true)
                },
            )
            .unwrap();
    }
    assert_eq!(count, through as usize);
}

/* === Tests === */
