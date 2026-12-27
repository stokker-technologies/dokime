/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Arrow Durability and Saved Reads

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read},
    num::NonZeroUsize,
    result,
    time::Duration,
};

// Third Party Imports
use arrow_array::{Array, StructArray, UInt64Array};
use harmos_domain::message::postcard::Value;
use prost::Message;
use prost_types::{
    DescriptorProto, FieldDescriptorProto, MessageOptions, OneofDescriptorProto,
    field_descriptor_proto::{Label, Type},
};
use rusqlite::Connection;
use sha2::{Digest, Sha256};

use zip::ZipArchive;

// Local Imports
use super::fixture::{self, Row};

use dokime_protocol::model;
use dokime_protocol::model::DataExpression;
use dokime_protocol::model::Downsample;
use dokime_protocol::model::FftDetrend;
use dokime_protocol::model::FftWindow;
use dokime_protocol::model::FieldReference;
use dokime_protocol::model::FilterOperator;
use dokime_protocol::model::GridAxisEntry;
use dokime_protocol::model::GridChart;
use dokime_protocol::model::GridHighlight;
use dokime_protocol::model::PlotFftOptions;
use dokime_protocol::model::Reduction;
use dokime_storage::{
    ArchivedContent, ArchivedNativeFile, BatchSelection, Error, Evidence, ExecutionCut, ExecutionState, KindWindow, NumericWindow, Result,
    Sample, SampleWindow, StorageSettings, Store, StoredArtifact, storage_defaults,
};

use dokime_protocol::host::UnevaluatedOutcome;
use dokime_protocol::host::evidence::OperatorNote;
use dokime_protocol::host::evidence::RecordsAppendRequest;
use dokime_protocol::host::execution_outcome;
use dokime_protocol::host::plots::PlotRequest;
use dokime_protocol::host::{CycleSummary, ExecutionOutcome};
use dokime_protocol::model::Aggregate;
use dokime_protocol::model::AggregateExpression;
use dokime_protocol::model::ArtifactMetadata;
use dokime_protocol::model::ExactNumber;
use dokime_protocol::model::Metadata;
use dokime_protocol::model::PlotFilter;
use dokime_protocol::model::RecordContract;
use dokime_protocol::model::RecordContracts;
use dokime_protocol::model::Termination;
use dokime_protocol::model::TransformExpression;
use dokime_protocol::model::data_expression;
use dokime_protocol::model::transform_expression;
use dokime_protocol::model::value;
use dokime_storage::OutcomeCounts;
use harmos_protocol::model::Declarations;
use harmos_protocol::model::StreamDeclaration;
use harmos_protocol::model::{FileMetadata, FileReference};

/* === Constants === */

/// Positions a Fresh Store Saves Before Its First Sample: the Execution's Opening and the Stream Schema's Registration.
const BASE: u64 = 2;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, PartialEq, Message)]
struct ContainerRow {
    #[prost(uint64, tag = "1")]
    value: u64,

    #[prost(string, tag = "2")]
    label: String,

    #[prost(btree_map = "string,uint64", tag = "3")]
    counts: BTreeMap<String, u64>,

    #[prost(uint64, repeated, tag = "4")]
    series: Vec<u64>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/// Select the First `rows` Samples of a Fresh Store's Single Stream.
fn selection(rows: u64) -> BatchSelection<'static> {
    selection_at(BASE + rows)
}
fn selection_at(through: u64) -> BatchSelection<'static> {
    BatchSelection {
        execution: "execution",
        stream: "readings",
        after: 0,
        through,
        start_ns: i64::MIN,
        end_ns: i64::MAX,
    }
}
/// Window the First `rows` Samples of a Fresh Store's Single Stream.
fn numeric(rows: u64) -> NumericWindow<'static> {
    numeric_at(BASE + rows)
}
fn numeric_at(through: u64) -> NumericWindow<'static> {
    NumericWindow {
        execution: "execution",
        stream: "readings",
        field: "value",
        after: 0,
        through,
        start_ns: i64::MIN,
        end_ns: i64::MAX,
        bins: NonZeroUsize::new(16).unwrap(),
        steady: false,
    }
}

/* === Tests === */

#[tokio::test(flavor = "multi_thread")]
async fn read_sessions_keep_the_samples_saved_when_they_began() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    store.append_samples("execution", &fixture::samples(128)).await?;
    store.flush().await?;
    let through = store.accepted_frontier("execution")?;
    // The Tally Follows Saved Samples Asynchronously.
    tokio::time::timeout(Duration::from_secs(10), store.tally().wait_for(|tally| tally.samples == 128)).await.unwrap().unwrap();

    // Saving More After a Session Began Leaves Its Rows Exactly as They Were.
    let (reader, cancellation) = store.read_session()?;
    store.append_samples("execution", &fixture::samples(1)).await?;
    store.flush().await?;
    assert_eq!(reader.accepted_frontier("execution")?, through);
    assert!(store.accepted_frontier("execution")? > through);
    let rows = reader.sample_page("execution", "readings", 0, through, NonZeroUsize::new(256).unwrap())?;
    assert_eq!(rows.len(), 128);
    assert_eq!(rows.iter().map(|row| row.position).collect::<Vec<_>>(), (through - 127..=through).collect::<Vec<_>>());
    assert_eq!(reader.sample_frontier("execution", "readings", 0, through)?, through);
    assert_eq!(reader.numeric_bounds("execution", "readings", "value", through)?, Some((0, 127)));
    drop(cancellation);
    assert!(reader.sample_page("execution", "readings", 0, through, NonZeroUsize::new(256).unwrap()).is_err());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cartesian_display_budget_counts_vertices_without_time_bucket_reduction() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(41);
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.source_ns = (index * index) as i64;
    }
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    for limit in [1, 2, 3, 4, 20, 41, 80] {
        let ((frame, count, groups), summaries) = store.cartesian_window(KindWindow {
            window: NumericWindow {
                bins: NonZeroUsize::new(1).unwrap(),
                ..numeric(41)
            },
            x: Some("value"),
            z: None,
            color: Some("value"),
            group: None,
            limit,
        })?;
        assert_eq!(count, 41);
        // Each Point Carries Its Colour Value Beside Its Coordinates.
        assert_eq!(frame.series[0].color.len(), frame.series[0].y.len());
        assert!(frame.series[0].color.iter().zip(&frame.series[0].y).all(|(color, y)| color.value == y.value));
        assert_eq!(groups, vec![(String::new(), 41)]);
        // The Statistics Cover Every Sample, However Few Points Are Drawn.
        let summary = &summaries[""];
        assert_eq!((summary.count, summary.ranges()), (41, [40.0, 40.0]));
        assert!((summary.length - 40.0 * 2.0_f64.sqrt()).abs() < 1e-12);
        assert_eq!(frame.point_count, limit.min(41) as u64);
        assert_eq!(frame.series[0].y.len(), limit.min(41));
        if limit >= 41 {
            assert_eq!(
                frame.series[0].y.iter().map(|point| point.value).collect::<Vec<_>>(),
                (0..41).map(|value| Some(value as f64)).collect::<Vec<_>>()
            );
        }
    }
    let grouped = KindWindow {
        window: numeric(41),
        x: Some("value"),
        z: None,
        color: None,
        group: Some("label"),
        limit: 2,
    };
    assert!(store.cartesian_window(grouped).is_err());
    for limit in [3, 4, 20, 41] {
        let grouped = KindWindow {
            window: numeric(41),
            x: Some("value"),
            z: None,
            color: None,
            group: Some("label"),
            limit,
        };
        let ((frame, count, groups), summaries) = store.cartesian_window(grouped)?;
        assert_eq!(count, 41);
        assert_eq!(
            summaries.values().map(|summary| summary.count).collect::<Vec<_>>(),
            groups.iter().map(|(_, count)| *count).collect::<Vec<_>>()
        );
        assert_eq!(frame.point_count, limit as u64);
        assert_eq!(frame.series.len(), 3);
        assert_eq!(groups.iter().map(|(_, count)| count).sum::<u64>(), count);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_single_sample_peak_survives_every_reduction_and_the_finest_read_is_exact() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(8192);
    samples[1237].row = Row { value: 100_000, ..Default::default() }.encode_to_vec();
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let stored: Vec<_> = samples.iter().map(|s| Some(Row::decode(s.row.as_slice()).unwrap().value as f64)).collect();
    for limit in [4, 64, 1024, samples.len()] {
        let window = NumericWindow {
            bins: NonZeroUsize::new(limit / 4).unwrap(),
            start_ns: 0,
            end_ns: samples.len() as i64 - 1,
            ..numeric(samples.len() as u64)
        };
        let (time, summary, _) = store.sampled_time_series_window(window, Downsample::MinMax, limit)?;
        assert_eq!(summary.count, samples.len() as u64);
        let ((xy, _, _), _) = store.cartesian_window(KindWindow {
            window,
            x: Some("value"),
            z: None,
            color: Some("value"),
            group: None,
            limit,
        })?;
        for column in [&time, &xy.series[0]] {
            let values: Vec<_> = column.y.iter().map(|point| point.value).collect();
            assert!(values.len() <= limit);
            assert!(values.contains(&Some(100_000.)));
            if limit == samples.len() {
                assert_eq!(values, stored);
            }
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn time_series_preserves_all_samples_within_budget_for_every_technique() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    store.append_samples("execution", &fixture::samples(41)).await?;
    store.flush().await?;
    for technique in [Downsample::Unspecified, Downsample::Auto, Downsample::Raw, Downsample::MinMax, Downsample::Lttb] {
        for count in [1, 2, 41] {
            for limit in [count, count + 39] {
                let (column, summary, selected) = store.sampled_time_series_window(
                    NumericWindow {
                        bins: NonZeroUsize::new(1).unwrap(),
                        ..numeric(count as u64)
                    },
                    technique,
                    limit,
                )?;
                assert_eq!(selected, count as u64);
                assert_eq!(summary.count, selected);
                assert_eq!(
                    column.y.iter().map(|point| point.value).collect::<Vec<_>>(),
                    (0..count).map(|value| Some(value as f64)).collect::<Vec<_>>()
                );
                assert_eq!(column.x.len(), count);
            }
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn pages_of_interleaved_streams_continue_after_one_execution_position() -> Result<()> {
    // Two Streams Save Their Samples in Alternating Runs of Separate Flushes.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    catalog.streams.push(StreamDeclaration {
        id: "levels".into(),
        ..catalog.streams[0].clone()
    });
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    for stream in ["readings", "levels"] {
        store.open_stream("execution", stream)?;
    }
    for (run, stream) in ["readings", "levels", "readings", "levels"].into_iter().enumerate() {
        for sample in fixture::samples(3) {
            let sequence = run as u64 * 3 + sample.sequence;
            store
                .append_samples(
                    "execution",
                    &[Sample {
                        stream: stream.into(),
                        sequence,
                        ..sample
                    }],
                )
                .await?;
            store.flush().await?;
        }
    }
    let through = store.accepted_frontier("execution")?;

    // Pages of Two Continue After the Last Position Delivered and Return Every Sample Once, in Order.
    let (mut after, mut read) = (0, Vec::new());
    loop {
        let page = store.sample_window(SampleWindow {
            execution: "execution",
            streams: &[],
            fields: &[],
            after,
            through,
            start_ns: i64::MIN,
            end_ns: i64::MAX,
            latest: false,
            limit: NonZeroUsize::new(2).unwrap(),
        })?;
        let Some(last) = page.last() else { break };
        after = last.position;
        read.extend(page.iter().map(|sample| sample.position));
    }
    assert_eq!(read.len(), 12);
    assert!(read.is_sorted_by(|earlier, later| earlier < later), "{read:?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn request_reads_replay_exact_windows_and_cuts() -> Result<()> {
    // Save One Immutable Source Block.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    store.append_samples("execution", &fixture::samples(6)).await?;
    store.flush().await?;
    let cut = store.cut("execution")?;
    let (reader, cancellation) = store.read_session()?;
    let mut expected = Vec::new();
    store.read_batches(selection(6), &["value".into()], |batch| {
        expected.push(batch);
        Ok(true)
    })?;
    let mut actual = Vec::new();
    reader.read_batches(selection(6), &["value".into()], |batch| {
        actual.push(batch);
        Ok(true)
    })?;
    assert_eq!(actual, expected);

    // Different Projections and Windows Read the Same Saved Samples.
    let expression = FieldReference::new("readings").field("label");
    let value = reader.document_value(&cut, &expression)?;
    assert_eq!(value.kind, Some(value::Kind::Text("group2".into())));
    let values = reader.sample_window(SampleWindow {
        execution: "execution",
        streams: &["readings".into()],
        fields: &[],
        after: BASE + 1,
        through: BASE + 4,
        start_ns: i64::MIN,
        end_ns: i64::MAX,
        latest: false,
        limit: NonZeroUsize::new(6).unwrap(),
    })?;
    assert_eq!(values.iter().map(|sample| sample.position).collect::<Vec<_>>(), (BASE + 2..=BASE + 4).collect::<Vec<_>>());
    let earlier = reader.sample_page("execution", "readings", 0, BASE + 3, NonZeroUsize::new(6).unwrap())?;
    assert_eq!(earlier.iter().map(|sample| sample.position).collect::<Vec<_>>(), (BASE + 1..=BASE + 3).collect::<Vec<_>>());

    // Cancellation Ends the Request's Reads.
    drop(cancellation);
    assert!(reader.document_value(&cut, &expression).is_err());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn finite_numeric_reads_keep_selection_and_request_boundaries() -> Result<()> {
    // Save and Reopen One Stream.
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    store.append_samples("execution", &fixture::samples(6)).await?;
    store.flush().await?;
    drop(store);
    attached.close().await?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let cut = store.cut("execution")?;
    let (reader, cancellation) = store.read_session()?;

    // Share the Full Selection Across Preview, Statistics, RMS and Nested Document Reads.
    let (_, summary, count) = reader.time_series_window(numeric(6))?;
    assert_eq!(count, 6);
    assert_eq!(
        summary.mean.unwrap().kind,
        Some(value::Kind::Exact(ExactNumber {
            negative: false,
            numerator: "5".into(),
            denominator: "2".into(),
        }))
    );
    let statistics = reader.numeric_statistics(&numeric(6))?;
    assert_eq!(statistics.count, 6);
    assert_eq!(statistics.sum.unwrap().kind, Some(value::Kind::UnsignedInteger(15)));
    assert_eq!(reader.numeric_rms(&numeric(6))?, (55.0_f64 / 6.0).sqrt());
    let expression = DataExpression {
        kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
            input: Some(Box::new(FieldReference::new("readings").field("value"))),
            kind: Aggregate::Sum as i32,
            percentile: 0.0,
        }))),
        ..Default::default()
    };
    assert_eq!(reader.document_value(&cut, &expression)?.kind, Some(value::Kind::UnsignedInteger(15)));

    // Retained Positions, Source Windows and Filters Must Not Reuse the Full Selection.
    let (_, _, count) = reader.time_series_window(numeric(3))?;
    assert_eq!(count, 3);
    let (_, summary, count) = reader.time_series_window(NumericWindow { after: BASE + 3, ..numeric(6) })?;
    assert_eq!(count, 3);
    assert_eq!(summary.mean.unwrap().kind, Some(value::Kind::UnsignedInteger(4)));
    let (_, summary, count) = reader.time_series_window(NumericWindow { start_ns: 2, end_ns: 4, ..numeric(6) })?;
    assert_eq!(count, 3);
    assert_eq!(summary.mean.unwrap().kind, Some(value::Kind::UnsignedInteger(3)));
    let request = PlotRequest {
        stream: "readings".into(),
        y_keys: vec!["value".into()],
        filters: vec![PlotFilter {
            expression: Some(FieldReference::new("readings").field("value")),
            operator: FilterOperator::Ge as i32,
            value: Some(model::Value {
                kind: Some(value::Kind::UnsignedInteger(4)),
            }),
        }],
        ..Default::default()
    };
    reader.plot_selection(&cut, &request)?;
    let filtered = reader.numeric_statistics(&numeric(6))?;
    assert_eq!(filtered.count, 2);
    assert_eq!(filtered.sum.unwrap().kind, Some(value::Kind::UnsignedInteger(9)));
    reader.plot_selection(&cut, &PlotRequest { filters: Vec::new(), ..request })?;
    assert_eq!(reader.numeric_statistics(&numeric(6))?.count, 6);

    // Each Selected Group Has Its Own Numeric Values.
    reader.plot_selection(
        &cut,
        &PlotRequest {
            stream: "readings".into(),
            series_by: Some("label".into()),
            ..Default::default()
        },
    )?;
    let groups = reader.plot_group_values(numeric(6), "label", 3)?;
    assert_eq!(groups.len(), 3);
    for (group, sum) in groups.iter().zip([3, 5, 7]) {
        reader.select_plot_group(Some(group))?;
        let statistics = reader.numeric_statistics(&numeric(6))?;
        assert_eq!(statistics.count, 2);
        assert_eq!(statistics.sum.unwrap().kind, Some(value::Kind::UnsignedInteger(sum)));
    }
    reader.select_plot_group(None)?;
    assert_eq!(reader.numeric_statistics(&numeric(6))?.count, 6);

    // Cancellation Applies Even After a Result Was Computed; Another Request Has Its Own Saved Image.
    drop(cancellation);
    assert!(reader.numeric_rms(&numeric(6)).is_err());
    drop(reader);
    store.append_samples("execution", &fixture::samples(2)).await?;
    store.flush().await?;
    let (reader, _cancellation) = store.read_session()?;
    assert_eq!(reader.numeric_statistics(&numeric(8))?.count, 8);
    assert_eq!(reader.numeric_statistics(&numeric(6))?.count, 6);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn frequency_selects_latest_source_samples_across_long_history_and_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut settings = storage_defaults();
    settings.flush_rows = NonZeroUsize::new(32).unwrap();
    let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(2048);
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.source_ns = if index < 2032 { index as i64 * 120_000_000_000 } else { (259_200 + index as i64 - 2032) * 1_000_000_000 };
        sample.row = Row {
            value: [10, 11, 10, 9][index % 4],
            label: String::new(),
        }
        .encode_to_vec();
    }
    for batch in samples.chunks(32) {
        store.append_samples("execution", batch).await?;
    }
    store.flush().await?;
    let fixed = store.cut("execution")?.frontier;
    let mut late = samples[0].clone();
    late.sequence = 2049;
    late.row = Row { value: 999, label: String::new() }.encode_to_vec();
    store.append_samples("execution", &[late]).await?;
    store.flush().await?;
    let options = PlotFftOptions {
        input_samples: Some(16),
        sample_rate_hz: Some(1.0),
        window: FftWindow::Rectangular as i32,
        detrend: FftDetrend::Mean as i32,
        ..Default::default()
    };
    let read = |store: &Store, through| {
        store.spectrum_window(
            KindWindow {
                window: numeric_at(through),
                x: None,
                z: None,
                color: None,
                group: None,
                limit: 32,
            },
            &options,
        )
    };
    let (column, count, _) = read(&store, fixed)?;
    assert_eq!(count, 16);
    let peak = column.y.iter().enumerate().max_by(|(_, a), (_, b)| a.value.unwrap().total_cmp(&b.value.unwrap())).unwrap().0;
    assert_eq!(column.x[peak].kind, Some(value::Kind::Number(0.25)));
    assert!((column.y[peak].value.unwrap() - 1.0).abs() < 1e-10);
    assert_eq!(read(&store, store.cut("execution")?.frontier)?.0, column);
    let axes = [9, 10, 11].map(|value| GridAxisEntry {
        key: value.to_string(),
        label: value.to_string(),
        ..Default::default()
    });
    let cell = DataExpression {
        kind: Some(data_expression::Kind::Stream(FieldReference {
            identifier: "readings".into(),
            field: "value".into(),
        })),
        ..Default::default()
    };
    let highlight = GridHighlight {
        row: Some(cell.clone()),
        column: Some(cell),
        label: "Selected Cell".into(),
    };
    let read_grid = |store: &Store, frames: usize, highlights: &[GridHighlight]| {
        let kind = KindWindow {
            window: numeric_at(fixed),
            x: Some("value"),
            z: Some("value"),
            color: None,
            group: None,
            limit: 9 * frames,
        };
        let chart = GridChart {
            rows: axes.to_vec(),
            columns: axes.to_vec(),
            highlights: highlights.to_vec(),
            ..Default::default()
        };
        store.grid_window(kind, &chart, Reduction::Mean)
    };
    let (grid, count) = read_grid(&store, 2, std::slice::from_ref(&highlight))?;

    assert_eq!(count, 2);
    let history = read_grid(&store, 2048, std::slice::from_ref(&highlight))?.0.frames;
    assert_eq!((history.len(), &history[2046..]), (2048, &grid.frames[..]));
    assert_eq!(
        grid.frames.iter().map(|frame| frame.instant.as_str()).collect::<Vec<_>>(),
        ["1970-01-04T00:00:14Z", "1970-01-04T00:00:15Z"]
    );
    assert_eq!(grid.frames[1].values.iter().copied().filter(|value| *value != 0.0).collect::<Vec<_>>(), [9.0]);
    assert_eq!(
        grid.frames.iter().flat_map(|frame| frame.highlights.iter().map(|cell| (cell.row, cell.column))).collect::<Vec<_>>(),
        [(1, 1), (0, 0)]
    );
    let refused = store.spectrum_window(
        KindWindow {
            window: numeric_at(fixed),
            x: None,
            z: None,
            color: None,
            group: None,
            limit: 8,
        },
        &options,
    );
    assert!(refused.is_err());
    store.close_streams("execution")?;
    drop(store);
    attached.close().await?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    assert_eq!(read(&store, fixed)?.0, column);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_samples_stay_readable_at_their_cut_and_closed_streams_refuse_more() -> Result<()> {
    let root = tempfile::tempdir()?;
    let settings = StorageSettings {
        write_flush_interval: Duration::from_secs(3600),
        ..storage_defaults()
    };
    let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
    store.create(&fixture::execution())?;
    let mut short = fixture::execution();
    short.identifier = "short".into();
    store.create(&short)?;
    store.open_stream("execution", "readings")?;
    store.append_samples("execution", &fixture::samples(1024)).await?;

    // Sealing the Short Run Leaves the Running Sibling's Pending Samples on Their Own Flush Schedule.
    let saved = attached.storage().get_saved_position();
    assert!(saved.sequence < attached.storage().cursor_accepted().sequence);
    store.close("short", Termination::Completed, ExecutionOutcome::default()).await?;
    store.seal("short", Default::default())?;
    assert_eq!(attached.storage().get_saved_position(), saved);

    store.flush().await?;
    let cut = store.cut("execution")?;
    let mut live = 0;
    store.read_batches(selection_at(cut.frontier), &["value".into()], |batch| {
        live += batch.num_rows();
        Ok(true)
    })?;
    assert_eq!(live, 1024);

    // A Finite Read Keeps Its Cut While More Samples Are Saved.
    let (finite, _cancellation) = store.read_session()?;
    store.append_samples("execution", &fixture::samples(10)).await?;
    store.flush().await?;
    let mut count = 0;
    finite.read_batches(selection_at(cut.frontier), &["value".into()], |batch| {
        count += batch.num_rows();
        let values = batch.column(1).as_any().downcast_ref::<StructArray>().unwrap();
        assert_eq!(values.num_columns(), 1);
        assert!(values.column(0).as_any().downcast_ref::<UInt64Array>().is_some());
        Ok(true)
    })?;
    assert_eq!(count, 1024);
    assert_eq!(store.cut("execution")?.frontier, cut.frontier + 10);

    // A Failed Closure Leaves the Stream Open; a Closed Stream Refuses Samples, Across Reopening.
    let db = Connection::open(root.path().join("evidence/storage.sqlite3"))?;
    db.execute_batch(
        "CREATE TRIGGER refuse_closure BEFORE UPDATE OF closed ON streams BEGIN SELECT RAISE(ABORT,'injected closure failure'); END;",
    )?;
    assert!(store.close_streams("execution").is_err());
    assert!(!store.streams_closed("execution")?);
    db.execute_batch("DROP TRIGGER refuse_closure;")?;
    store.close_streams("execution")?;
    assert!(store.streams_closed("execution")?);
    let saved = store.cut("execution")?.frontier;
    assert!(store.append_samples("execution", &fixture::samples(1)).await.is_err());
    drop(finite);
    drop(store);
    attached.close().await?;
    let (reopened, _attached) = Store::open_attached(root.path()).await?;
    assert_eq!(reopened.cut("execution")?.frontier, saved);
    assert_eq!(reopened.tally().borrow().samples, 1034);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn execution_archive_orders_native_content_deterministically() -> Result<()> {
    // Seal Source Evidence.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store
        .close(
            "execution",
            Termination::Completed,
            ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
            },
        )
        .await?;
    store.seal("execution", Default::default())?;

    // Export Opposite Source Inventory Orders.
    let mut archives = Vec::new();
    for names in [["first", "second"], ["second", "first"]] {
        let mut content = ArchivedContent::default();
        for name in names {
            let data = name.as_bytes();
            let digest = Sha256::digest(data).to_vec();
            let reference = FileReference {
                metadata: Some(FileMetadata {
                    id: name.into(),
                    scope: Some("execution/execution".into()),
                    media_type: "application/octet-stream".into(),
                    expected_length: Some(data.len() as u64),
                    expected_sha256: Some(digest.clone()),
                }),
                length: data.len() as u64,
                sha256: digest,
                ..Default::default()
            };
            content.files.push(ArchivedNativeFile {
                reference,
                source: Box::new(Cursor::new(data.to_vec())),
            });
            let artifact = StoredArtifact {
                artifact: Some(ArtifactMetadata {
                    artifact_id: name.into(),
                    ..Default::default()
                }),
                ..Default::default()
            };
            content.artifacts.push(artifact.encode_to_vec());
        }
        let mut archive = Vec::new();
        store.write_execution_archive("execution", &mut archive, content)?;
        archives.push(archive);
    }
    assert_eq!(archives[0], archives[1]);

    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn compressed_long_execution_restarts_and_archive_preserves_bytes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let rows = fixture::samples(65_536);
    store.append_samples("execution", &rows).await?;
    store.flush().await?;
    drop(store);
    attached.close().await?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.append_samples("execution", &fixture::samples(4096)).await?;
    store.close_streams("execution")?;
    store
        .close(
            "execution",
            Termination::Completed,
            ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
            },
        )
        .await?;
    store.seal("execution", Default::default())?;
    assert_eq!(store.cut("execution")?.state, ExecutionState::Sealed);
    let mut archive = Vec::new();
    store.write_execution_archive("execution", &mut archive, Default::default())?;
    let archive_bytes = archive.clone();
    let mut zip = ZipArchive::new(Cursor::new(archive))?;
    let mut copied = Vec::new();
    zip.by_name("telemetry/001 readings.arrow")?.read_to_end(&mut copied)?;
    // The Archive Copies the Stream as One Arrow File in the Export Layout.
    let source = copied;
    let exported = arrow_ipc::reader::FileReader::try_new(Cursor::new(source.clone()), None)?
        .map(|batch| batch.map(|batch| batch.num_rows()))
        .sum::<result::Result<usize, _>>()?;
    assert_eq!(exported, 65_536 + 4096);
    let (_directory, catalog) = fixture::catalog(&archive_bytes)?;
    let (size, sha256): (i64, Vec<u8>) =
        catalog.query_row("SELECT size,sha256 FROM files WHERE role='telemetry' AND stream='readings'", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
    assert_eq!(size as usize, source.len());
    assert_eq!(sha256, Sha256::digest(&source).to_vec());
    let window = SampleWindow {
        execution: "execution",
        streams: &[],
        fields: &[],
        after: 0,
        through: u64::MAX,
        start_ns: i64::MIN,
        end_ns: i64::MAX,
        latest: true,
        limit: NonZeroUsize::new(2).unwrap(),
    };
    assert_eq!(store.sample_window(window)?.len(), 2);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn live_statistics_equal_one_pass_over_the_same_rows() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct Reading {
        #[prost(double, optional, tag = "1")]
        value: Option<f64>,
    }

    // Declare an Optional Measurement So Rows Can Miss It; Small Flushes Save Previews Between Appends
    let open = async || -> Result<((tempfile::TempDir, dokime_storage::Attached), Store)> {
        let root = tempfile::tempdir()?;
        let settings = StorageSettings {
            flush_rows: NonZeroUsize::new(512).unwrap(),
            ..storage_defaults()
        };
        let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
        let mut execution = fixture::execution();
        let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
        let file = &mut catalog.types.as_mut().unwrap().file[0];
        file.syntax = Some("proto2".into());
        file.message_type[0].field[0].r#type = Some(Type::Double as i32);
        execution.catalog = catalog.encode_to_vec();
        store.create(&execution)?;
        store.open_stream("execution", "readings")?;
        Ok(((root, attached), store))
    };
    let rows = (0..4000usize)
        .map(|index| {
            let value = match index % 13 {
                0 => None,
                1 => Some(f64::NAN),
                2 => Some(f64::INFINITY),
                _ => Some(((index * 7919) % 1009) as f64 * 0.25 - 100.0),
            };
            Sample {
                stream: "readings".into(),
                // Repeated and Earlier Source Times Exercise the Time Buckets.
                source_ns: (index as i64 / 3) * 1_000_000 - if index % 97 == 0 { 5_000_000 } else { 0 },
                sequence: index as u64,
                row: Reading { value }.encode_to_vec(),
                ..Default::default()
            }
        })
        .collect::<Vec<_>>();

    // Save Uneven Flushes, So Saved Statistics Cover Only Part of the Rows
    let (_incremental, live) = open().await?;
    for chunk in [&rows[..700], &rows[700..1901], &rows[1901..3500], &rows[3500..]] {
        live.append_samples("execution", chunk).await?;
        live.flush().await?;
    }
    let (reader, _cancellation) = live.read_session()?;
    let through = reader.accepted_frontier("execution")?;

    // Save the Same Rows at Once, and Read Them Again Without Their Saved Statistics
    let (whole_root, whole) = open().await?;
    whole.append_samples("execution", &rows).await?;
    whole.flush().await?;
    let window = NumericWindow {
        bins: NonZeroUsize::new(64).unwrap(),
        ..numeric_at(through)
    };
    let bounds = |store: &Store| store.numeric_bounds("execution", "readings", "value", through);
    let incremental =
        (bounds(&reader)?, reader.series_summary(&window)?, reader.histogram_window(window, 24)?, reader.time_series_window(window)?);
    let once = (bounds(&whole)?, whole.series_summary(&window)?, whole.histogram_window(window, 24)?, whole.time_series_window(window)?);
    assert_eq!(incremental, once);

    // An Open Execution's Full-History Median Waits for the Seal; Ranking Its Rows Gives the Exact Median
    assert_eq!(once.1.median, None);
    let (sealed_root, sealed) = open().await?;
    sealed.append_samples("execution", &rows).await?;
    sealed.flush().await?;
    sealed.close_streams("execution")?;
    sealed.close("execution", Termination::Completed, Default::default()).await?;
    sealed.seal("execution", Default::default())?;
    let (reader, _cancellation) = sealed.read_session()?;
    let median = reader.series_summary(&window)?.median;
    assert_eq!(reader.numeric_statistics(&window)?.median, median);

    // A Sealed Sub-Range Ranks Its Own Values; the Field's Full-Range Median Never Stands In
    let recent = NumericWindow { start_ns: 1_000_000_000, ..window };
    let own = reader.series_summary(&recent)?.median;
    assert!(own.is_some() && own != median);
    assert_eq!(reader.numeric_statistics(&recent)?.median, own);
    sealed.retain_ranks("execution")?;
    drop((reader, sealed));
    let (directory, attached) = sealed_root;
    attached.close().await?;
    let (reopened, _attached) = Store::open_attached(directory.path()).await?;
    assert_eq!(reopened.series_summary(&window)?.median, median);

    // Without Saved Previews, a Whole-Stream Read Rebuilds Them From the Rows and Answers the Same.
    Connection::open(whole_root.0.path().join("evidence/storage.sqlite3"))?.execute("DELETE FROM stream_previews", [])?;
    let (reader, _cancellation) = whole.read_session()?;
    assert_eq!((bounds(&reader)?, reader.series_summary(&window)?, reader.histogram_window(window, 24)?), (once.0, once.1, once.2));

    // Missing, NaN and Infinite Values Are Missing Measurements Everywhere
    let finite = rows.iter().filter(|row| Reading::decode(row.row.as_slice()).unwrap().value.is_some_and(f64::is_finite)).count();
    assert_eq!(incremental.1.count, finite as u64);
    assert_eq!(incremental.2.series.bins.iter().map(|bin| bin.count).sum::<u64>(), finite as u64);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_seeks_to_the_matching_batches_of_a_growing_chunk() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut cuts = Vec::new();
    // One Chunk, Three Commits. The Third Batch Arrives Late.
    for (batch, start) in [0, 20, 10].into_iter().enumerate() {
        let rows = (0..10)
            .map(|offset| Sample {
                stream: "readings".into(),
                sequence: batch as u64 * 10 + offset,
                source_ns: (start + offset as i64) * 1000,
                row: Row { value: offset, label: String::new() }.encode_to_vec(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        store.append_samples("execution", &rows).await?;
        cuts.push(store.flush().await?);
    }
    for (after, through, start_ns, end_ns, expected) in
        [(cuts[1], cuts[2], i64::MIN, i64::MAX, 20..30), (0, cuts[2], 11_000, 16_000, 21..27), (cuts[0], cuts[1], 20_000, 29_000, 10..20)]
    {
        let before = attached.work().await?;
        let rows = store.sample_window(SampleWindow {
            execution: "execution",
            streams: &[],
            fields: &[],
            after,
            through,
            start_ns,
            end_ns,
            latest: false,
            limit: NonZeroUsize::MAX,
        })?;
        assert_eq!(rows.iter().map(|row| row.sequence).collect::<Vec<_>>(), expected.collect::<Vec<_>>());
        assert_eq!(attached.work().await?.source_rows - before.source_rows, 10);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn live_series_match_full_reads_after_late_samples_and_resolution_changes() -> Result<()> {
    let root = tempfile::tempdir()?;
    let settings = StorageSettings {
        flush_interval: Duration::ZERO,
        ..storage_defaults()
    };
    let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut rows = fixture::samples(268);
    for (index, row) in rows.iter_mut().enumerate() {
        row.source_ns = 997 + index as i64 * 1000;
    }
    // A New Extreme Inside an Old Cell, Then a New Earliest Value.
    rows[256].source_ns = rows[13].source_ns;
    rows[260].source_ns = 17;
    let mut first = None;
    for (range, bins) in [(0..256, 16), (256..260, 8), (260..264, 32), (264..268, 32)] {
        store.append_samples("execution", &rows[range.clone()]).await?;
        let through = store.flush().await?;
        let before = attached.work().await?;
        let (reader, _cancel) = store.read_session()?;
        let (start_ns, end_ns) = reader.live_bounds("execution", "readings", "value", through)?.unwrap().unwrap();
        let window = NumericWindow {
            start_ns,
            end_ns,
            bins: NonZeroUsize::new(bins).unwrap(),
            ..numeric_at(through)
        };
        let live = reader.live_time_series_window(window, Downsample::MinMax, 64)?.unwrap();
        if range.start == 256 || range.start == 264 {
            assert_eq!(attached.work().await?.source_rows - before.source_rows, range.len() as u64);
        }
        assert_eq!(live, reader.time_series_window(window)?);
        assert_eq!(reader.live_time_series_window(window, Downsample::Auto, 64)?, Some(live));
        first.get_or_insert(window);
    }
    // A Prior Cut Cannot Borrow Later Rows. At Seal the Full Read Includes the Exact Median.
    assert!(store.live_time_series_window(first.unwrap(), Downsample::Auto, 64)?.is_none());
    store.close_streams("execution")?;
    store.close("execution", Termination::Completed, Default::default()).await?;
    store.seal("execution", Default::default())?;
    let (_, summary, count) = store.time_series_window(numeric(rows.len() as u64))?;
    assert_eq!(count, rows.len() as u64);
    assert!(summary.median.is_some());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_live_span_totals_closed_chunks_without_reading_their_rows() -> Result<()> {
    let root = tempfile::tempdir()?;
    let settings = StorageSettings {
        flush_rows: NonZeroUsize::new(4096).unwrap(),
        ..storage_defaults()
    };
    let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    // Integers Past an Exact Float, a Long Gap and Samples Saved Long After Their Source Time
    let rows = 100_000_usize;
    let samples = (0..rows)
        .map(|index| {
            let gap = if index < 40_000 { 0 } else { 7_654_321_000 };
            let late = if index % 5003 == 5002 { 6_000_000_000 } else { 0 };
            Sample {
                stream: "readings".into(),
                source_ns: 1_788_220_800_123_456_789 + index as i64 * 1_000_000 + gap - late,
                sequence: index as u64,
                row: Row {
                    value: (1 << 54) + ((index * 7919) % 1009) as u64,
                    label: String::new(),
                }
                .encode_to_vec(),
                ..Default::default()
            }
        })
        .collect::<Vec<_>>();
    for batch in samples.chunks(5000) {
        store.append_samples("execution", batch).await?;
        store.flush().await?;
    }
    let through = store.accepted_frontier("execution")?;
    let last = samples[rows - 1].source_ns;
    let gap = samples[40_000].source_ns;

    // Ends Within Cells, on a Sample, Beside and Inside the Gap
    let ends = [last - 1, last - 12_345_678, gap + 30_000_000_000, gap, gap - 1, gap - 3_000_000_000];
    for (end_ns, seconds) in ends.into_iter().flat_map(|end| [10, 25, 60].map(|seconds| (end, seconds))) {
        let window = NumericWindow {
            start_ns: end_ns - seconds * 1_000_000_000,
            end_ns,
            bins: NonZeroUsize::new(100).unwrap(),
            steady: true,
            ..numeric_at(through)
        };
        // Each Longer Span Outgrows the Cells Kept for Shorter Ones.
        assert_eq!(store.live_bounds("execution", "readings", "value", through)?.unwrap().unwrap().1, last);
        let before = attached.work().await?.source_rows;
        let (column, summary, count) = store.live_time_series_window(window, Downsample::Auto, 50)?.unwrap();
        let read = attached.work().await?.source_rows - before;

        let mut selected = samples
            .iter()
            .filter(|sample| (window.start_ns..=end_ns).contains(&sample.source_ns))
            .map(|sample| Row::decode(sample.row.as_slice()).unwrap().value)
            .collect::<Vec<_>>();
        let (expected, whole, expected_count) = store.sampled_time_series_window(window, Downsample::Auto, 50)?;
        assert_eq!((count, expected_count), (selected.len() as u64, selected.len() as u64));
        // Integer Extremes and Means Are Exact.
        assert_eq!((column, &summary.min, &summary.max, &summary.mean), (expected, &whole.min, &whole.max, &whole.mean));
        selected.sort_unstable();
        let mean = selected.iter().map(|value| u128::from(*value) - (1 << 54)).sum::<u128>() as f64 / count as f64;
        let deviation = selected.iter().map(|value| ((value - (1 << 54)) as f64 - mean).powi(2)).sum::<f64>() / count as f64;
        let relative = |left: f64, right: f64| (left - right).abs() <= 1e-9 * right.abs();
        assert!(relative(summary.rms.unwrap(), whole.rms.unwrap()));
        // Deviations Lose Their Last Digits Beside 2^54.
        assert!((summary.std.unwrap() - deviation.sqrt()).abs() < 4.0);
        if seconds == 60 && end_ns > gap {
            assert!(read < selected.len() as u64 / 2, "{read} of {} rows read", selected.len());
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn live_plots_fold_new_rows_into_what_one_read_of_every_row_draws() -> Result<()> {
    // One Store Refreshed as Rows Arrive, and at Each Refresh a Fresh Store Saving the Same Rows at Once
    let open = async |rows: &[Sample]| -> Result<((tempfile::TempDir, dokime_storage::Attached), Store)> {
        let root = tempfile::tempdir()?;
        let settings = StorageSettings {
            flush_rows: NonZeroUsize::new(512).unwrap(),
            ..storage_defaults()
        };
        let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
        store.create(&fixture::execution())?;
        store.open_stream("execution", "readings")?;
        if !rows.is_empty() {
            store.append_samples("execution", rows).await?;
            store.flush().await?;
        }
        Ok(((root, attached), store))
    };
    let rows = (0..24_000_usize)
        .map(|index| Sample {
            stream: "readings".into(),
            source_ns: index as i64 * 10_000_000,
            sequence: index as u64,
            row: Row {
                value: ((index * 7919) % 1009) as u64,
                label: String::new(),
            }
            .encode_to_vec(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    let (_live_root, live) = open(&[]).await?;
    let draw = |store: &Store, window_s: Option<i64>| -> Result<_> {
        let through = store.accepted_frontier("execution")?;
        let (start, end) = store.live_bounds("execution", "readings", "value", through)?.unwrap().unwrap();
        let window = NumericWindow {
            start_ns: window_s.map_or(start, |seconds| start.max(end - seconds * 1_000_000_000)),
            end_ns: end,
            bins: NonZeroUsize::new(100).unwrap(),
            ..numeric_at(through)
        };
        Ok(store.live_time_series_window(window, Downsample::Unspecified, 50)?.unwrap())
    };
    for saved in (3000..=rows.len()).step_by(3000) {
        live.append_samples("execution", &rows[saved - 3000..saved]).await?;
        live.flush().await?;
        let (_once_root, once) = open(&rows[..saved]).await?;
        // A Sliding Minute and the Whole Run Draw the Same Points and Statistics as One Read of Every Row.
        for window_s in [Some(60), None] {
            let ((column, summary, count), (expected, whole, rows)) = (draw(&live, window_s)?, draw(&once, window_s)?);
            assert_eq!((column, count, &summary.min, &summary.max, &summary.mean), (expected, rows, &whole.min, &whole.max, &whole.mean));
            // Merging Cells as the Run Grows Rounds the Spread Differently Only in Its Last Digits.
            assert!((summary.std.unwrap() - whole.std.unwrap()).abs() < 1e-9 && summary.count == whole.count && summary.median.is_none());
        }
        // A Live Whole-Run Box Keeps Its Count and Extremes Exact and Its Quartiles Within One Fine Bin Until the Seal.
        let summary = live.live_box_window(numeric_at(live.accepted_frontier("execution")?))?.unwrap();
        let mut values = rows[..saved].iter().map(|row| Row::decode(row.row.as_slice()).unwrap().value).collect::<Vec<_>>();
        values.sort();
        let exact = |value: u64| {
            Some(model::Value {
                kind: Some(value::Kind::UnsignedInteger(value)),
            })
        };
        assert_eq!((summary.count, &summary.min, &summary.max), (saved as u64, &exact(values[0]), &exact(values[saved - 1])));
        for (quartile, rank) in [(summary.q1, 0.25), (summary.median, 0.5), (summary.q3, 0.75)] {
            let Some(value::Kind::Number(quartile)) = quartile.and_then(|quartile| quartile.kind) else { unreachable!() };
            assert!((quartile - values[(rank * (saved - 1) as f64) as usize] as f64).abs() <= 1.0 && summary.outliers.is_empty());
        }
    }

    // A Cut Behind the Series Reads Its Rows Instead.
    let window = NumericWindow {
        start_ns: 0,
        end_ns: 1_000_000_000,
        ..numeric(10)
    };
    assert!(live.live_time_series_window(window, Downsample::Unspecified, 1)?.is_none());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn live_plots_keep_their_drawn_part_until_a_growing_run_widens_its_groups() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let samples = (0..7_000_usize).map(|index| (index as i64 * 10_000_000, ((index * 7919) % 1009) as u64)).collect::<Vec<_>>();
    let rows = samples
        .iter()
        .enumerate()
        .map(|(sequence, &(source_ns, value))| Sample {
            stream: "readings".into(),
            source_ns,
            sequence: sequence as u64,
            row: Row { value, label: String::new() }.encode_to_vec(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    // The First, Lowest, Highest and Last Sample of Each Group, Its Edges at Multiples of Its Width.
    let grouped = |start: i64, end: i64, width: i64| {
        samples
            .iter()
            .filter(|(at, _)| (start..=end).contains(at))
            .collect::<Vec<_>>()
            .chunk_by(|a, b| a.0 / width == b.0 / width)
            .flat_map(|group| {
                let value = |sample: &&&(i64, u64)| sample.1;
                let points =
                    [group[0], group.iter().min_by_key(value).unwrap(), group.iter().max_by_key(value).unwrap(), group[group.len() - 1]];
                points.into_iter().copied().collect::<std::collections::BTreeSet<_>>()
            })
            .collect::<Vec<_>>()
    };

    // Pages Half a Second Apart of the Whole Run, Which Outgrows Its Groups of Four Cells, and of a Sliding 40 Seconds
    let (cell, bins) = (1_i64 << 27, 100);
    let mut drawn = [None::<(i64, i64, Vec<(i64, u64)>)>, None];
    let mut widened = 0;
    let mut saved = 0;
    for through in (6_000..=rows.len()).step_by(50) {
        store.append_samples("execution", &rows[saved..through]).await?;
        store.flush().await?;
        saved = through;
        let end = samples[through - 1].0;
        let whole = if end < 5 * cell * bins { 4 * cell } else { 5 * cell };
        for (last, (start, width)) in drawn.iter_mut().zip([(0, whole), (end - 40_000_000_000, 5 * cell / 2)]) {
            // Never Coarser Than the Window Split Into the Requested Bins
            assert!(width * bins <= end - start + bins);
            let window = NumericWindow {
                start_ns: start,
                end_ns: end,
                bins: NonZeroUsize::new(bins as usize).unwrap(),
                steady: true,
                ..numeric_at(store.accepted_frontier("execution")?)
            };
            let (column, ..) = store.live_time_series_window(window, Downsample::Unspecified, 50)?.unwrap();
            // A Page the Live Series Cannot Serve Reads Its Rows and Draws the Same Groups.
            assert_eq!(column, store.sampled_time_series_window(window, Downsample::Unspecified, 50)?.0);
            let page = column
                .instants
                .iter()
                .zip(&column.y)
                .map(|(at, value)| {
                    let at = at.parse::<prost_types::Timestamp>().unwrap();
                    (at.seconds * 1_000_000_000 + i64::from(at.nanos), value.value.unwrap() as u64)
                })
                .collect::<Vec<_>>();
            assert_eq!(page, grouped(start, end, width));
            // Between Pages Only the Groups Cut by the Window's Ends Change, Unless the Groups Widen.
            if let Some((until, before, points)) = last.take() {
                let kept = |points: &[(i64, u64)]| {
                    let from = (start + width - 1) / width * width;
                    points.iter().copied().filter(|(at, _)| (from..until / before * before).contains(at)).collect::<Vec<_>>()
                };
                assert_eq!(kept(&points) == kept(&page), before == width);
                widened += usize::from(before != width);
            }
            *last = Some((end, width, page));
        }
    }
    assert_eq!(widened, 1);

    // Steady Groups Exceed the Requested Four Points per Bin by at Most a Quarter and One Group; Fewer Than 64 Never Do.
    let through = store.accepted_frontier("execution")?;
    let mut exceeded = false;
    for bins in [1, 4, 63, 64, 65, 100, 300] {
        for end_ns in (30_000_000_000..=samples[rows.len() - 1].0).step_by(1_000_000_000) {
            let window = NumericWindow {
                start_ns: end_ns - 29_990_000_000,
                end_ns,
                bins: NonZeroUsize::new(bins).unwrap(),
                steady: true,
                ..numeric_at(through)
            };
            let (column, ..) = store.live_time_series_window(window, Downsample::Unspecified, 4 * bins)?.unwrap();
            let most = if bins < 64 { bins } else { (5 * bins).div_ceil(4) + 1 };
            assert!(column.y.len() <= 4 * most, "{bins} bins drew {} points", column.y.len());
            exceeded |= column.y.len() > 4 * bins;
        }
    }
    assert!(exceeded);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn live_histograms_at_filtered_records_fold_new_records_into_what_one_read_draws() -> Result<()> {
    // Declare Status Records Labelled Kept or Dropped, Each Sampling the Readings at Its Instant.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let contracts = RecordContracts {
        records: vec![RecordContract {
            metadata: Some(Metadata {
                identifier: "status".into(),
                ..Default::default()
            }),
            message: "fixture.Row".into(),
            ..Default::default()
        }],
    };
    catalog.sections.push(Default::default());
    let section = catalog.sections.last_mut().unwrap();
    section.r#type = "dokime.model.v1.RecordContracts".into();
    section.payload = contracts.encode_to_vec();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    let sampled = FieldReference::new("readings").field("value").at("status", None);
    let request = PlotRequest {
        x_expression: Some(sampled.clone()),
        filters: vec![PlotFilter {
            expression: Some(sampled.detail("label")),
            operator: FilterOperator::Eq as i32,
            value: Some(model::Value {
                kind: Some(value::Kind::Text("kept".into())),
            }),
        }],
        ..Default::default()
    };
    for step in 1..=6_u64 {
        // Each Step Saves Its Records Before the Readings Reaching Them, So Its Last Record Waits to Settle, and
        // Widens the Value Range So the Histogram Re-Bins.
        let indexes = (step - 1) * 20..step * 20;
        for index in indexes.clone() {
            let label = if index % 3 == 0 { "dropped" } else { "kept" };
            let payload = RecordsAppendRequest {
                payload: Row { value: index, label: label.into() }.encode_to_vec(),
                ..Default::default()
            };
            let evidence = Evidence {
                kind: "record:status".into(),
                source_ns: index as i64 * 10_000_000 + 5_000_000,
                payload: payload.encode_to_vec(),
                ..Default::default()
            };
            store.append("execution", evidence).await?;
        }
        let mut rows = fixture::samples(20);
        for (row, index) in rows.iter_mut().zip(indexes) {
            (row.source_ns, row.sequence) = (index as i64 * 10_000_000, index);
            row.row = Row {
                value: (index * 7919) % 1009 * step,
                label: String::new(),
            }
            .encode_to_vec();
        }
        store.append_samples("execution", &rows).await?;
        store.flush().await?;

        // The Live Bounds and Histogram Equal One Read of Every Record, but for the Median, Which Waits for the Seal.
        let cut = store.cut("execution")?;
        let selected = store.plot_selection(&cut, &request)?;
        let Some(data_expression::Kind::Stream(field)) = &selected.request.x_expression.as_ref().unwrap().kind else { unreachable!() };
        let (start_ns, end_ns) = store.live_bounds("execution", "", &field.field, cut.frontier)?.unwrap().unwrap();
        assert_eq!(Some((start_ns, end_ns)), store.numeric_bounds("execution", "", &field.field, cut.frontier)?);
        let window = NumericWindow {
            stream: "",
            field: &field.field,
            start_ns,
            end_ns,
            ..numeric_at(cut.frontier)
        };
        let (live, full) = (store.live_histogram_window(window, 12)?.unwrap(), store.histogram_window(window, 12)?);
        assert_eq!((&live.series, &live.mean, &live.mode), (&full.series, &full.mean, &full.mode));
        assert!((live.std.unwrap() - full.std.unwrap()).abs() < 1e-9);
        assert_eq!(live.series.count, (0..step * 20).filter(|index| index % 3 != 0).count() as u64);

        // A Cut Behind the Series Reads Its Rows Instead.
        assert!(store.live_histogram_window(NumericWindow { through: 1, ..window }, 12)?.is_none());
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn whole_run_plots_keep_every_bin_across_many_chunks() -> Result<()> {
    // Save Forty-Four Hours of One Sample per Second in Closed Chunks of 4096 Rows and a Tail
    let root = tempfile::tempdir()?;
    let settings = StorageSettings {
        flush_rows: NonZeroUsize::new(4096).unwrap(),
        ..storage_defaults()
    };
    let (store, _attached) = Store::open_attached_with(root.path(), settings).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let rows = 160_000_usize;
    let samples = (0..rows)
        .map(|index| Sample {
            stream: "readings".into(),
            source_ns: index as i64 * 1_000_000_000,
            sequence: index as u64,
            row: Row {
                value: ((index * 7919) % 1009) as u64,
                label: String::new(),
            }
            .encode_to_vec(),
            ..Default::default()
        })
        .collect::<Vec<_>>();
    for batch in samples.chunks(20_000) {
        store.append_samples("execution", batch).await?;
        store.flush().await?;
    }
    let through = store.accepted_frontier("execution")?;
    let pyramids: i64 = Connection::open(root.path().join("evidence/storage.sqlite3"))?.query_row(
        "SELECT COUNT(DISTINCT chunk) FROM chunk_buckets",
        [],
        |row| row.get(0),
    )?;
    assert!(pyramids >= 8);

    // A Whole-Run Plot at 2500 Bins Draws Each Bin's First, Extreme and Last Values, in Time Order
    let window = NumericWindow {
        bins: NonZeroUsize::new(2500).unwrap(),
        ..numeric_at(through)
    };
    let (column, summary, count) = store.time_series_window(window)?;
    assert_eq!((summary.count, count), (rows as u64, rows as u64));
    let bins = store.numeric_bins(window)?;
    assert_eq!(bins.len(), 2500);
    assert_eq!(bins.iter().map(|bin| bin.count).sum::<u64>(), rows as u64);
    // Exact Bins Draw 9855 Points; Only Values Hidden in a Grid Cell Spanning Two Bins Can Be Missed (9648 Drawn).
    assert!((9600..=9855).contains(&column.y.len()), "{} points", column.y.len());
    let times = column.x.iter().map(|x| match x.kind {
        Some(value::Kind::Number(seconds)) => seconds,
        _ => f64::NAN,
    });
    assert!(times.collect::<Vec<_>>().windows(2).all(|pair| pair[0] < pair[1]));
    let values = column.y.iter().filter_map(|y| y.value).collect::<Vec<_>>();
    assert_eq!((values.iter().copied().fold(f64::MAX, f64::min), values.iter().copied().fold(f64::MIN, f64::max)), (0.0, 1008.0));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn box_summaries_equal_the_library_from_one_pass() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct Reading {
        #[prost(double, optional, tag = "1")]
        value: Option<f64>,
    }

    // Save Missing, Nonfinite, Ordinary and Far Values in Blocks of 1500 Rows
    let values = (0..30_000usize)
        .map(|index| match (index % 13, index % 50) {
            (0, _) => None,
            (1, _) => Some(f64::NAN),
            (2, _) => Some(f64::INFINITY),
            (_, 7) => Some(index as f64 * if index % 100 == 7 { 1e4 } else { -1e4 }),
            _ => Some(((index * 7919) % 1009) as f64 * 0.25 - 100.0),
        })
        .collect::<Vec<_>>();
    let open = async |query_bytes: usize| -> Result<((tempfile::TempDir, dokime_storage::Attached), Store)> {
        let root = tempfile::tempdir()?;
        let mut settings = storage_defaults();
        settings.query_bytes = NonZeroUsize::new(query_bytes).unwrap();
        let (store, attached) = Store::open_attached_with(root.path(), settings).await?;
        let mut execution = fixture::execution();
        let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
        let file = &mut catalog.types.as_mut().unwrap().file[0];
        file.syntax = Some("proto2".into());
        file.message_type[0].field[0].r#type = Some(Type::Double as i32);
        execution.catalog = catalog.encode_to_vec();
        store.create(&execution)?;
        store.open_stream("execution", "readings")?;
        let rows = values
            .iter()
            .enumerate()
            .map(|(index, value)| Sample {
                stream: "readings".into(),
                source_ns: index as i64 * 1_000_000,
                sequence: index as u64,
                row: Reading { value: *value }.encode_to_vec(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        for chunk in rows.chunks(1500) {
            store.append_samples("execution", chunk).await?;
            store.flush().await?;
        }
        Ok(((root, attached), store))
    };

    // The Library Summarizes the Window's Finite Values in Row Order
    let window = NumericWindow {
        start_ns: 999_500_000,
        ..numeric(values.len() as u64)
    };
    let finite = values[1000..].iter().flatten().copied().filter(|value| value.is_finite()).collect::<Vec<_>>();
    let schema =
        std::sync::Arc::new(arrow_schema::Schema::new(vec![arrow_schema::Field::new("y", arrow_schema::DataType::Float64, false)]));
    let mut writer = harmos_query::TableWriter::new(schema.clone())?;
    writer.push(
        &arrow_array::RecordBatch::try_new(schema, vec![std::sync::Arc::new(arrow_array::Float64Array::from(finite.clone()))])?,
        &mut || Ok(()),
    )?;
    let plan = harmos_query::transform::Transform::BoxSummary(harmos_domain::model::storage::query::transform::statistics::BoxSummary {
        field: harmos_query::transform::FieldPath::from("y"),
        max_outliers: 8,
        memory_bytes: 1 << 20,
        scratch_bytes: 1 << 20,
    });
    let library = writer.finish()?.transform(&plan, &mut || Ok(()))?.reader()?.next(&mut || Ok(()))?.unwrap();
    let column = |name: &str| library.column_by_name(name).unwrap().as_any().downcast_ref::<arrow_array::Float64Array>().unwrap().value(0);
    let outliers = library.column_by_name("outliers").unwrap().as_any().downcast_ref::<arrow_array::ListArray>().unwrap().value(0);
    let mut outliers = outliers.as_any().downcast_ref::<arrow_array::Float64Array>().unwrap().values().to_vec();
    outliers.sort_by(f64::total_cmp);
    let number = |value: f64| Some(model::Value { kind: Some(value::Kind::Number(value)) });
    let expected = (
        (finite.len() as u64, number(finite.iter().copied().fold(f64::INFINITY, f64::min))),
        (number(column("q1")), number(column("median")), number(column("q3"))),
        (column("lower_whisker"), column("upper_whisker"), outliers),
    );
    assert!(expected.2.2.len() == 8 && finite.iter().filter(|value| value.abs() >= 1e4).count() > 8);

    // A Window Within the Query Budget and One Beyond It Both Equal the Library.
    for query_bytes in [storage_defaults().query_bytes.get(), 256 * 1024] {
        let (_root, store) = open(query_bytes).await?;
        let (summary, outliers) = store.box_window(window, 8)?;
        assert_eq!(outliers, finite.iter().filter(|&&v| v < summary.lower_whisker || v > summary.upper_whisker).count() as u64);
        let actual = (
            (summary.count, summary.min),
            (summary.q1, summary.median, summary.q3),
            (summary.lower_whisker, summary.upper_whisker, summary.outliers),
        );
        assert_eq!(actual, expected);
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn integer_document_medians_are_float64() -> Result<()> {
    let base = 1_152_921_504_606_847_975u64;
    for signed in [false, true] {
        let root = tempfile::tempdir()?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        let mut execution = fixture::execution();
        if signed {
            let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
            catalog.types.as_mut().unwrap().file[0].message_type[0].field[0].r#type = Some(Type::Int64 as i32);
            execution.catalog = catalog.encode_to_vec();
        }
        store.create(&execution)?;
        store.open_stream("execution", "readings")?;
        let mut samples = fixture::samples(3);
        for (sample, magnitude) in samples.iter_mut().zip([base + 1, base, base + 2]) {
            let value = if signed { (-(magnitude as i64)) as u64 } else { magnitude };
            sample.row = Row { value, label: "large".into() }.encode_to_vec();
        }
        store.append_samples("execution", &samples).await?;
        store.flush().await?;
        let input = FieldReference::new("readings").field("value");
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                input: Some(Box::new(input)),
                kind: Aggregate::Median as i32,
                ..Default::default()
            }))),
            ..Default::default()
        };
        let cut = store.cut("execution")?;
        let sign = if signed { -1.0 } else { 1.0 };
        let expected = value::Kind::Number(sign * (base + 1) as f64);
        assert_eq!(store.document_value(&cut, &expression)?.kind, Some(expected));

        // An Even Selection Takes the Float64 Midpoint.
        let held = ExecutionCut { frontier: BASE + 2, ..cut };
        let expected = value::Kind::Number(sign * (base as f64 + (base + 1) as f64) / 2.0);
        assert_eq!(store.document_value(&held, &expression)?.kind, Some(expected));

        // Literal Expressions Use the Same Float64 Median.
        let literal = if signed { value::Kind::Integer(-(base as i64)) } else { value::Kind::UnsignedInteger(base) };
        let expected = value::Kind::Number(sign * base as f64);
        let input = DataExpression {
            kind: Some(data_expression::Kind::Literal(model::Value { kind: Some(literal) })),
            ..Default::default()
        };
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                input: Some(Box::new(input)),
                kind: Aggregate::Median as i32,
                ..Default::default()
            }))),
            ..Default::default()
        };
        assert_eq!(store.document_value(&held, &expression)?.kind, Some(expected));
    }
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn statistics_medians_match_native_integer_medians() -> Result<()> {
    let base = (1u64 << 60) + 487;
    for signed in [false, true] {
        let root = tempfile::tempdir()?;
        let (store, _attached) = Store::open_attached(root.path()).await?;
        let mut execution = fixture::execution();
        if signed {
            let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
            catalog.types.as_mut().unwrap().file[0].message_type[0].field[0].r#type = Some(Type::Int64 as i32);
            execution.catalog = catalog.encode_to_vec();
        }
        store.create(&execution)?;
        store.open_stream("execution", "readings")?;
        let mut samples = fixture::samples(3);
        for (sample, magnitude) in samples.iter_mut().zip([base, base + 4097, base + 8194]) {
            let value = if signed { (-(magnitude as i64)) as u64 } else { magnitude };
            sample.row = Row { value, label: "large".into() }.encode_to_vec();
        }
        store.append_samples("execution", &samples).await?;
        store.flush().await?;
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                input: Some(Box::new(FieldReference::new("readings").field("value"))),
                kind: Aggregate::Median as i32,
                ..Default::default()
            }))),
            ..Default::default()
        };
        // A Partial Window Ranks Exactly; the Open Stream's Whole History Is Estimated From Its Histogram Within One Fine Bin.
        for rows in [2, 3] {
            let through = BASE + rows;
            let cut = ExecutionCut {
                frontier: through,
                ..store.cut("execution")?
            };
            let expected = store.document_value(&cut, &expression)?;
            let median = store.numeric_statistics(&numeric_at(through))?.median;
            if rows == 2 {
                assert_eq!(median, Some(expected));
                continue;
            }
            let Some(value::Kind::Number(estimated)) = median.and_then(|median| median.kind) else {
                panic!("expected an estimated number")
            };
            let exact = if signed { -((base + 4097) as f64) } else { (base + 4097) as f64 };
            assert!((estimated - exact).abs() <= exact.abs() * 1e-3, "{estimated} vs {exact}");
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn large_integer_numeric_statistics_use_library_statistics() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(3);
    for (sample, value) in samples.iter_mut().zip([u64::MAX, u64::MAX - 2, u64::MAX - 1]) {
        sample.row = Row { value, label: "large".into() }.encode_to_vec();
    }
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let statistics = store.numeric_statistics(&numeric(3))?;
    assert_eq!(statistics.count, 3);
    assert_eq!(statistics.stddev, 0.0);
    assert_eq!(store.numeric_rms(&numeric(3))?, (u64::MAX - 1) as f64);
    Ok(())
}
#[tokio::test(flavor = "multi_thread")]
async fn integer_statistics_keep_exact_values_and_float_ranks_across_reopen() -> Result<()> {
    let root = tempfile::tempdir()?;
    let base = 1_152_921_504_606_847_975u64;
    let input = FieldReference::new("readings").field("value");
    {
        let (store, _attached) = Store::open_attached(root.path()).await?;
        store.create(&fixture::execution())?;
        store.open_stream("execution", "readings")?;
        let mut samples = fixture::samples(101);
        for (index, sample) in samples.iter_mut().enumerate() {
            sample.row = Row {
                value: base + index as u64 * 100,
                label: "large".into(),
            }
            .encode_to_vec();
        }
        store.append_samples("execution", &samples).await?;
        store.flush().await?;
    }
    let (store, _attached) = Store::open_attached(root.path()).await?;
    for kind in [value::Kind::Integer(-(base as i64)), value::Kind::UnsignedInteger(base)] {
        let input = DataExpression {
            kind: Some(data_expression::Kind::Literal(model::Value { kind: Some(kind.clone()) })),
            ..Default::default()
        };
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                input: Some(Box::new(input)),
                kind: Aggregate::Percentile as i32,
                percentile: 95.0,
            }))),
            ..Default::default()
        };
        let answer = store.document_value(&store.cut("execution")?, &expression)?;
        let Some(value::Kind::Number(actual)) = answer.kind else {
            panic!("Library Ranks Return Floating-Point Values");
        };
        let expected = match kind {
            value::Kind::Integer(value) => value as f64,
            value::Kind::UnsignedInteger(value) => value as f64,
            _ => unreachable!(),
        };
        assert!((actual - expected).abs() <= expected.abs() * f64::EPSILON);
    }
    for (start_ns, end_ns, count, minimum, mean, maximum) in
        [(0, 100, 101, base, base + 5_000, base + 10_000), (20, 60, 41, base + 2_000, base + 4_000, base + 6_000)]
    {
        let (_, summary, selected) = store.time_series_window(NumericWindow { start_ns, end_ns, ..numeric(101) })?;
        assert_eq!(selected, count);
        for (value, expected) in [(&summary.min, minimum), (&summary.mean, mean), (&summary.max, maximum)] {
            assert_eq!(value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(expected)));
        }
    }
    let statistics = store.numeric_statistics(&numeric(101))?;
    for (value, expected) in [
        (&statistics.min, base),
        (&statistics.max, base + 10_000),
        (&statistics.first, base),
        (&statistics.last, base + 10_000),
        (&statistics.mean, base + 5_000),
    ] {
        assert_eq!(value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(expected)));
    }
    for (value, expected) in [(&statistics.p05, base + 500), (&statistics.p95, base + 9_500), (&statistics.p99, base + 9_900)] {
        let Some(value::Kind::Number(actual)) = value.as_ref().unwrap().kind else {
            panic!("Library Ranks Return Floating-Point Values");
        };
        assert!((actual - expected as f64).abs() <= expected as f64 * f64::EPSILON);
    }
    for (kind, expected) in [
        (Aggregate::Min, statistics.min.as_ref().unwrap()),
        (Aggregate::Max, statistics.max.as_ref().unwrap()),
        (Aggregate::Mean, statistics.mean.as_ref().unwrap()),
        (Aggregate::Sum, statistics.sum.as_ref().unwrap()),
    ] {
        let (frame, count, _) = store.category_window(
            KindWindow {
                window: numeric(101),
                x: Some("label"),
                z: None,
                color: None,
                group: None,
                limit: 8,
            },
            &[(kind, 0.)],
            true,
        )?;
        assert_eq!(count, 101);
        assert_eq!(&frame.series[0].totals[0], expected);
    }
    let sum = statistics.sum.as_ref().unwrap();
    assert_eq!(
        sum.kind,
        Some(value::Kind::Exact(ExactNumber {
            negative: false,
            numerator: ((base as u128 + 5_000) * 101).to_string(),
            denominator: "1".into(),
        }))
    );
    for (kind, percentile, expected) in [
        (Aggregate::Percentile, 5.0, base + 500),
        (Aggregate::Percentile, 95.0, base + 9_500),
        (Aggregate::Min, 0.0, base),
        (Aggregate::Max, 0.0, base + 10_000),
        (Aggregate::First, 0.0, base),
        (Aggregate::Last, 0.0, base + 10_000),
        (Aggregate::Mean, 0.0, base + 5_000),
    ] {
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                input: Some(Box::new(input.clone())),
                kind: kind as i32,
                percentile,
            }))),
            ..Default::default()
        };
        let answer = store.document_value(&store.cut("execution")?, &expression)?;
        if kind == Aggregate::Percentile {
            let Some(value::Kind::Number(actual)) = answer.kind else {
                panic!("Library Ranks Return Floating-Point Values");
            };
            assert!((actual - expected as f64).abs() <= expected as f64 * f64::EPSILON);
        } else {
            assert_eq!(answer.kind, Some(value::Kind::UnsignedInteger(expected)));
        }
    }
    let expression = DataExpression {
        kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
            input: Some(Box::new(input)),
            kind: Aggregate::Sum as i32,
            percentile: 0.0,
        }))),
        ..Default::default()
    };
    assert_eq!(&store.document_value(&store.cut("execution")?, &expression)?, sum);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn rejected_rebuilt_root_preserves_its_database() -> Result<()> {
    let root = tempfile::tempdir()?;
    fs::create_dir(root.path().join("evidence"))?;
    let path = root.path().join("evidence/storage.sqlite3");
    let reference = tempfile::tempdir()?;
    drop(Store::open(reference.path())?);
    let identity: i64 =
        Connection::open(reference.path().join("evidence/storage.sqlite3"))?.query_row("PRAGMA application_id", [], |row| row.get(0))?;
    let old = Connection::open(&path)?;
    old.execute_batch(&format!("PRAGMA application_id={identity}; PRAGMA user_version=1; CREATE TABLE samples(payload BLOB); INSERT INTO samples VALUES(X'010203');"))?;
    drop(old);
    let before = fs::read(&path)?;
    assert!(matches!(Store::open(root.path()), Err(Error::Incompatible(_))));
    assert_eq!(fs::read(&path)?, before);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn record_intervals_anchor_before_aligning_to_later_samples() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    catalog.types.as_mut().unwrap().file[0].message_type.push(DescriptorProto {
        name: Some("Marker".into()),
        ..Default::default()
    });
    let contracts = RecordContracts {
        records: ["start", "finish"]
            .into_iter()
            .map(|id| RecordContract {
                metadata: Some(Metadata {
                    identifier: id.into(),
                    ..Default::default()
                }),
                message: "fixture.Marker".into(),
                ..Default::default()
            })
            .collect(),
    };
    catalog.sections.push(Default::default());
    let section = catalog.sections.last_mut().unwrap();
    section.r#type = "dokime.model.v1.RecordContracts".into();
    section.payload = contracts.encode_to_vec();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    for (record, time) in [
        ("start", 2_000_000_000),
        ("finish", 4_000_000_000),
        ("start", 6_000_000_000),
        ("finish", 10_000_000_000),
        ("start", 12_000_000_000),
        ("finish", 14_000_000_000),
        ("start", 16_000_000_000),
        ("finish", 22_000_000_000),
    ] {
        let payload = RecordsAppendRequest {
            payload: Vec::new(),
            ..Default::default()
        };
        store
            .append(
                "execution",
                Evidence {
                    kind: format!("record:{record}"),
                    source_ns: time,
                    payload: payload.encode_to_vec(),
                    ..Default::default()
                },
            )
            .await?;
    }
    let mut rows = fixture::samples(3);
    for (row, time) in rows.iter_mut().zip([1_000_000_000, 5_000_000_000, 9_000_000_000]) {
        row.source_ns = time;
    }
    store.append_samples("execution", &rows).await?;
    store.flush().await?;
    let expression = DataExpression {
        kind: Some(data_expression::Kind::Transform(Box::new(TransformExpression {
            input: Some(Box::new(DataExpression {
                kind: Some(data_expression::Kind::Record(FieldReference {
                    identifier: "finish".into(),
                    field: String::new(),
                })),
                ..Default::default()
            })),
            kind: Some(transform_expression::Kind::TimeBetween("start".into())),
        }))),
        ..Default::default()
    };
    let (reader, _cancel) = store.read_session()?;
    let cut = reader.cut("execution")?;
    let selected = reader.plot_selection(
        &cut,
        &PlotRequest {
            stream: "readings".into(),
            y_expressions: vec![expression.clone()],
            ..Default::default()
        },
    )?;
    let Some(data_expression::Kind::Stream(field)) = &selected.request.y_expressions[0].kind else { unreachable!() };
    let statistics = reader.numeric_statistics(&NumericWindow {
        field: &field.field,
        ..numeric_at(cut.frontier)
    })?;
    assert_eq!(statistics.count, 2);
    assert_eq!(statistics.mean.unwrap().kind, Some(value::Kind::Number(2.0)));

    // Anchor a Record-Only Selection to Its Occurrences, Without Repeating Values at Stream Samples.
    let selected = reader.plot_selection(
        &cut,
        &PlotRequest {
            x_expression: Some(expression),
            series_by: Some("label".into()),
            ..Default::default()
        },
    )?;
    let Some(data_expression::Kind::Stream(field)) = &selected.request.x_expression.as_ref().unwrap().kind else { unreachable!() };
    let histogram = reader.histogram_window(
        NumericWindow {
            stream: "",
            field: &field.field,
            ..numeric_at(cut.frontier)
        },
        2,
    )?;
    assert_eq!(histogram.series.count, 4);
    let bins = histogram.series.bins.iter().map(|bin| (bin.lower, bin.upper, bin.count)).collect::<Vec<_>>();
    assert_eq!(bins, vec![(2.0, 4.0, 2), (4.0, 6.0, 2)]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn telemetry_at_records_skips_rows_without_the_selected_field() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct AtRow {
        #[prost(uint64, optional, tag = "1")]
        value: Option<u64>,

        #[prost(uint64, optional, tag = "2")]
        other: Option<u64>,
    }

    // Declare Optional Measurements and Status Records
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let file = &mut catalog.types.as_mut().unwrap().file[0];
    file.syntax = Some("proto2".into());
    file.message_type[0].field[1].name = Some("other".into());
    file.message_type[0].field[1].r#type = Some(Type::Uint64 as i32);
    let contracts = RecordContracts {
        records: vec![RecordContract {
            metadata: Some(Metadata {
                identifier: "status".into(),
                ..Default::default()
            }),
            message: "fixture.Row".into(),
            ..Default::default()
        }],
    };
    catalog.sections.push(Default::default());
    let section = catalog.sections.last_mut().unwrap();
    section.r#type = "dokime.model.v1.RecordContracts".into();
    section.payload = contracts.encode_to_vec();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;

    let sampled = FieldReference::new("readings").field("value").at("status", None);
    for (rows, source_ns, count) in [
        (vec![(1, None, None)], 2, 0),
        (vec![(3, Some(10), None), (4, None, Some(20))], 5, 1),
        (vec![(6, Some(0), None), (7, None, Some(30))], 8, 2),
    ] {
        // Capture Measurements Followed by an Event
        let samples = rows
            .into_iter()
            .map(|(source_ns, value, other)| Sample {
                stream: "readings".into(),
                source_ns,
                row: AtRow { value, other }.encode_to_vec(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        store.append_samples("execution", &samples).await?;
        store
            .append(
                "execution",
                Evidence {
                    kind: "record:status".into(),
                    source_ns,
                    payload: RecordsAppendRequest::default().encode_to_vec(),
                    ..Default::default()
                },
            )
            .await?;

        // Check Missing Measurements and Present Zero Values
        let cut = store.cut("execution")?;
        assert_eq!(store.document_value(&cut, &sampled.clone().count())?.kind, Some(value::Kind::Integer(count)));
        let last = store.document_value(&cut, &sampled.clone().aggregate(Aggregate::Last))?;
        if count == 0 {
            assert!(matches!(last.kind, Some(value::Kind::Null(_))));
        } else {
            assert_eq!(last.kind, Some(value::Kind::UnsignedInteger(if count == 1 { 10 } else { 0 })));
            assert_eq!(store.document_value(&cut, &sampled.clone().sum())?.kind, Some(value::Kind::UnsignedInteger(10)));
        }
    }

    // Check Independent Fields and Ordinary Stream Attachments
    for expression in [FieldReference::new("readings").field("other"), FieldReference::new("readings").field("other").at("status", None)] {
        let filters = [PlotFilter {
            expression: Some(expression),
            operator: FilterOperator::Exists as i32,
            ..Default::default()
        }];
        let sum = store.document_value_filtered(&store.cut("execution")?, &sampled.clone().sum(), &filters)?;
        assert_eq!(sum.kind, Some(value::Kind::UnsignedInteger(10)));
    }

    // Check Sealed Evidence
    store.close_streams("execution")?;
    store
        .close(
            "execution",
            Termination::Completed,
            ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
            },
        )
        .await?;
    store.seal("execution", Default::default())?;
    assert_eq!(store.document_value(&store.cut("execution")?, &sampled.sum())?.kind, Some(value::Kind::UnsignedInteger(10)));
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn telemetry_at_records_leaves_out_samples_older_than_the_tolerance() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let contracts = RecordContracts {
        records: vec![RecordContract {
            metadata: Some(Metadata {
                identifier: "status".into(),
                ..Default::default()
            }),
            message: "fixture.Row".into(),
            ..Default::default()
        }],
    };
    catalog.sections.push(Default::default());
    let section = catalog.sections.last_mut().unwrap();
    section.r#type = "dokime.model.v1.RecordContracts".into();
    section.payload = contracts.encode_to_vec();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;

    // One Sample at 1 s; Records Before It, Soon After, Exactly at the Limit and One Nanosecond Past It.
    let mut samples = fixture::samples(1);
    samples[0].source_ns = 1_000_000_000;
    store.append_samples("execution", &samples).await?;
    for source_ns in [500_000_000, 1_200_000_000, 1_500_000_000, 1_500_000_001] {
        store
            .append(
                "execution",
                Evidence {
                    kind: "record:status".into(),
                    source_ns,
                    payload: RecordsAppendRequest::default().encode_to_vec(),
                    ..Default::default()
                },
            )
            .await?;
    }
    let cut = store.cut("execution")?;
    let held =
        |milliseconds: Option<u64>| FieldReference::new("readings").field("value").at("status", milliseconds.map(Duration::from_millis));
    for (expression, count) in [
        (held(None), 3),
        (held(Some(500)), 2),
        (held(Some(0)), 0),
        // Arithmetic and Every Plot of the Same Stream Keep Their Own Tolerance.
        (held(Some(200)) - held(Some(500)), 1),
    ] {
        assert_eq!(store.document_value(&cut, &expression.count())?.kind, Some(value::Kind::Integer(count)));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn telemetry_at_records_matches_live_and_sealed_over_a_million_rows() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let contracts = RecordContracts {
        records: vec![RecordContract {
            metadata: Some(Metadata {
                identifier: "status".into(),
                ..Default::default()
            }),
            message: "fixture.Row".into(),
            ..Default::default()
        }],
    };
    catalog.sections.push(Default::default());
    let section = catalog.sections.last_mut().unwrap();
    section.r#type = "dokime.model.v1.RecordContracts".into();
    section.payload = contracts.encode_to_vec();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    for start in (0..1_000_000).step_by(8192) {
        let samples = (start..(start + 8192).min(1_000_000))
            .map(|index| Sample {
                stream: "readings".into(),
                source_ns: index,
                sequence: index as u64,
                row: Row {
                    value: index as u64,
                    label: String::new(),
                }
                .encode_to_vec(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        store.append_samples("execution", &samples).await?;
    }
    store.flush().await?;
    for source_ns in [0, 499_999, 999_999, 1_000_000] {
        store
            .append(
                "execution",
                Evidence {
                    kind: "record:status".into(),
                    source_ns,
                    payload: RecordsAppendRequest {
                        payload: Row { value: 0, label: "connected".into() }.encode_to_vec(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                    ..Default::default()
                },
            )
            .await?;
    }
    let expression = FieldReference::new("readings").field("value").at("status", None).sum();
    let live = store.document_value(&store.cut("execution")?, &expression)?;
    assert_eq!(live.kind, Some(value::Kind::UnsignedInteger(2_499_997)));
    store.close_streams("execution")?;
    store
        .close(
            "execution",
            Termination::Completed,
            ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
            },
        )
        .await?;
    store.seal("execution", Default::default())?;
    assert_eq!(store.document_value(&store.cut("execution")?, &expression)?, live);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn typed_map_and_list_columns_survive_finalization_and_restart() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    let mut definition = fixture::execution();
    let mut catalog = Declarations::decode(definition.catalog.as_slice())?;
    let row = &mut catalog.types.as_mut().unwrap().file[0].message_type[0];
    row.nested_type.push(DescriptorProto {
        name: Some("CountsEntry".into()),
        options: Some(MessageOptions {
            map_entry: Some(true),
            ..Default::default()
        }),
        field: [("key", Type::String), ("value", Type::Uint64)]
            .into_iter()
            .enumerate()
            .map(|(i, (name, kind))| FieldDescriptorProto {
                name: Some(name.into()),
                number: Some(i as i32 + 1),
                label: Some(Label::Optional as i32),
                r#type: Some(kind as i32),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    row.field.push(FieldDescriptorProto {
        name: Some("counts".into()),
        number: Some(3),
        label: Some(Label::Repeated as i32),
        r#type: Some(Type::Message as i32),
        type_name: Some(".fixture.Row.CountsEntry".into()),
        ..Default::default()
    });
    row.field.push(FieldDescriptorProto {
        name: Some("series".into()),
        number: Some(4),
        label: Some(Label::Repeated as i32),
        r#type: Some(Type::Uint64 as i32),
        ..Default::default()
    });
    definition.catalog = catalog.encode_to_vec();
    store.create(&definition)?;
    store.open_stream("execution", "readings")?;
    let values = [
        ContainerRow {
            value: 1,
            label: "first".into(),
            counts: BTreeMap::from([("large".into(), u64::MAX)]),
            series: vec![0, u64::MAX],
        },
        ContainerRow {
            value: 2,
            label: "empty".into(),
            counts: Default::default(),
            series: Vec::new(),
        },
    ];
    let mut rows = fixture::samples(2);
    for (sample, value) in rows.iter_mut().zip(&values) {
        sample.row = value.encode_to_vec();
    }
    store.append_samples("execution", &rows).await?;
    store.close_streams("execution")?;
    drop(store);
    attached.close().await?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let rows = store.sample_page("execution", "readings", 0, BASE + 2, NonZeroUsize::new(2).unwrap())?;
    let actual = rows.iter().map(|sample| ContainerRow::decode(sample.row.as_slice())).collect::<result::Result<Vec<_>, _>>()?;
    assert_eq!(actual, values);
    Ok(())
}

/// The Host's Stored `harmos.batch` Encoding of `fixture.Row` Columns, Field by Field.
fn interval(start_ns: i64, period_ns: u64, values: &[u64], labels: &[&str]) -> Vec<u8> {
    let mut payload = Vec::new();
    start_ns.write(&mut payload);
    period_ns.write(&mut payload);
    (values.len() as u64).write(&mut payload);
    1_u8.write(&mut payload);
    values.len().write(&mut payload);
    for value in values {
        value.write(&mut payload);
    }
    labels.len().write(&mut payload);
    for label in labels {
        label.to_string().write(&mut payload);
    }
    payload
}

#[tokio::test(flavor = "multi_thread")]
async fn interval_batches_store_one_row_per_sample_on_their_grid() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let window = |through| SampleWindow {
        execution: "execution",
        streams: &[],
        fields: &[],
        after: 0,
        through,
        start_ns: i64::MIN,
        end_ns: i64::MAX,
        latest: false,
        limit: NonZeroUsize::new(64).unwrap(),
    };
    let observed = |samples: Vec<Sample>| {
        samples
            .into_iter()
            .map(|sample| {
                let row = Row::decode(sample.row.as_slice()).unwrap();
                (sample.position, sample.sequence, sample.source_ns, row.value, row.label)
            })
            .collect::<Vec<_>>()
    };

    // One Batch Row Becomes Three Samples at Its Start Plus Whole Periods.
    let first = interval(1_000, 10, &[7, 8, u64::MAX], &["a", "b", "c"]);
    assert_eq!(store.append_intervals("execution", "readings", &[&first], 1).await?, 3);
    store.flush().await?;
    let base = store.accepted_frontier("execution")? - 3;
    let expected = vec![
        (base + 1, 1, 1_000, 7, "a".to_owned()),
        (base + 2, 2, 1_010, 8, "b".to_owned()),
        (base + 3, 3, 1_020, u64::MAX, "c".to_owned()),
    ];
    assert_eq!(observed(store.sample_window(window(base + 3))?), expected);

    // A Malformed Batch Admits Nothing; the Next Batches Continue Positions and Sequence as One Append.
    let short = interval(1_030, 10, &[9, 10], &["d"]);
    assert!(store.append_intervals("execution", "readings", &[&short], 4).await.is_err());
    store.flush().await?;
    assert_eq!(store.accepted_frontier("execution")?, base + 3);
    let [second, third] = [interval(1_030, 10, &[9], &["d"]), interval(1_040, 10, &[10], &["e"])];
    assert_eq!(store.append_intervals("execution", "readings", &[&second, &third], 4).await?, 2);

    // Saved Rows Read Back Unchanged Across Reopening.
    store.flush().await?;
    let saved = store.cut("execution")?.frontier;
    assert_eq!(saved, base + 5);
    drop(store);
    attached.close().await?;
    let (reopened, _attached) = Store::open_attached(root.path()).await?;
    let mut expected = expected;
    expected.push((base + 4, 4, 1_030, 9, "d".to_owned()));
    expected.push((base + 5, 5, 1_040, 10, "e".to_owned()));
    assert_eq!(observed(reopened.sample_window(window(saved))?), expected);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn interval_batches_keep_absent_optional_values_absent() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct Point {
        #[prost(uint64, tag = "1")]
        x: u64,
    }
    #[derive(Clone, PartialEq, Message)]
    struct OptionalRow {
        #[prost(uint64, optional, tag = "1")]
        value: Option<u64>,

        #[prost(string, optional, tag = "2")]
        label: Option<String>,

        #[prost(double, optional, tag = "3")]
        ratio: Option<f64>,

        #[prost(bytes = "vec", optional, tag = "4")]
        raw: Option<Vec<u8>>,

        #[prost(message, optional, tag = "5")]
        point: Option<Point>,
    }

    // Declare a Row Whose Every Field Is Optional
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let file = &mut catalog.types.as_mut().unwrap().file[0];
    let x = file.message_type[0].field[0].clone();
    let row = &mut file.message_type[0];
    for (name, number, kind) in [("ratio", 3, Type::Double), ("raw", 4, Type::Bytes), ("point", 5, Type::Message)] {
        row.field.push(FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number),
            label: Some(Label::Optional as i32),
            r#type: Some(kind as i32),
            type_name: (kind == Type::Message).then(|| ".fixture.Point".into()),
            ..Default::default()
        });
    }
    for (index, field) in row.field.iter_mut().enumerate() {
        field.proto3_optional = Some(true);
        field.oneof_index = Some(index as i32);
        row.oneof_decl.push(OneofDescriptorProto {
            name: Some(format!("_{}", field.name())),
            ..Default::default()
        });
    }
    file.message_type.push(DescriptorProto {
        name: Some("Point".into()),
        field: vec![FieldDescriptorProto { name: Some("x".into()), ..x }],
        ..Default::default()
    });
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;

    // One Batch Holds a Full Sample, One of Zeros and One Without Any Value, Each Behind Its Presence Byte
    let mut batch = Vec::new();
    1_000_i64.write(&mut batch);
    10_u64.write(&mut batch);
    3_u64.write(&mut batch);
    1_u8.write(&mut batch);
    vec![Some(7_u64), Some(0), None].write(&mut batch);
    vec![Some("a".to_owned()), Some(String::new()), None].write(&mut batch);
    vec![Some(0.5_f64), Some(0.0), None].write(&mut batch);
    vec![Some(vec![0_u8, 255]), Some(vec![]), None].write(&mut batch);
    vec![Some(9_u64), Some(0), None].write(&mut batch);
    assert_eq!(store.append_intervals("execution", "readings", &[&batch], 1).await?, 3);
    store.flush().await?;

    // Values Read Back as Written, and an Absent One Is Null, Never Zero
    let cut = store.cut("execution")?;
    let samples = store.sample_page("execution", "readings", 0, cut.frontier, NonZeroUsize::new(8).unwrap())?;
    let rows = samples.iter().map(|sample| OptionalRow::decode(sample.row.as_slice())).collect::<result::Result<Vec<_>, _>>()?;
    let filled = |value: u64, label: &str, ratio, raw: &[u8], x| OptionalRow {
        value: Some(value),
        label: Some(label.into()),
        ratio: Some(ratio),
        raw: Some(raw.into()),
        point: Some(Point { x }),
    };
    assert_eq!(rows[..2], [filled(7, "a", 0.5, &[0, 255], 9), filled(0, "", 0.0, &[], 0)]);
    assert_eq!((rows[2].value, &rows[2].label, rows[2].ratio, &rows[2].raw), (None, &None, None, &None));
    for field in ["value", "ratio", "point.x"] {
        let field = FieldReference::new("readings").field(field);
        assert_eq!(store.document_value(&cut, &field.count())?.kind, Some(value::Kind::Integer(2)));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn interval_batches_of_many_streams_keep_every_sample() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let row = catalog.streams[0].row.clone();
    catalog.streams = (0..128)
        .map(|index| StreamDeclaration {
            id: format!("level.stream_{index:03}"),
            row: row.clone(),
            ..Default::default()
        })
        .collect();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    let labels = vec![""; 20_000];
    let values = (0..20_000).collect::<Vec<u64>>();
    for index in 0..128 {
        let stream = format!("level.stream_{index:03}");
        store.open_stream("execution", &stream)?;
        let payload = interval(index * 1_000, 1_000, &values, &labels);
        assert_eq!(store.append_intervals("execution", &stream, &[&payload], 1).await?, 20_000);
    }
    store.flush().await?;
    assert_eq!(store.read("execution")?.samples.len(), 128 * 20_000);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cycle_finality_seals_unstarted_without_inventing_a_verdict() -> Result<()> {
    // Admit Evidence Before Its Run.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    // Seal the Never-Started Execution.
    store.seal_unstarted("execution", Default::default()).await?;
    let sealed = store.read("execution")?;
    assert_eq!(sealed.state, ExecutionState::Sealed);
    assert_eq!(sealed.execution.termination, Termination::NotRun as i32);
    let counts = OutcomeCounts::from_outcomes(sealed.execution.outcome.iter());
    assert_eq!(counts.evaluated, 0);
    assert_eq!(counts.verdict, None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn cycle_archive_contains_report_notes_and_execution_folders() -> Result<()> {
    // Retain Both Owners and the Canonical Report Bytes.
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    let summary = CycleSummary {
        cycle_id: "cycle".into(),
        updated_at: Some(Default::default()),
        ..Default::default()
    };
    store.seal_unstarted("execution", Default::default()).await?;
    let report = b"<html>frozen</html>";
    let note = OperatorNote {
        note_id: "cycle-note".into(),
        message: "evidence".into(),
        ..Default::default()
    };
    let mut exports = Vec::new();
    for _ in 0..2 {
        let content = ArchivedContent {
            notes: vec![note.clone()],
            report: Some(ArchivedNativeFile {
                source: Box::new(Cursor::new(report.to_vec())),
                reference: FileReference {
                    length: report.len() as u64,
                    sha256: Sha256::digest(report).to_vec(),
                    ..Default::default()
                },
            }),
            ..Default::default()
        };
        let mut bytes = Vec::new();
        store.write_cycle_archive(summary.clone(), NonZeroUsize::new(1).unwrap(), &mut bytes, &mut Default::default(), content)?;
        exports.push(bytes);
    }
    assert_eq!(Sha256::digest(&exports[0]), Sha256::digest(&exports[1]));
    let mut archive = ZipArchive::new(Cursor::new(&exports[0]))?;
    let mut retained = Vec::new();
    archive.by_name("report.html")?.read_to_end(&mut retained)?;
    assert_eq!(retained, report);
    let (_directory, catalog) = fixture::catalog(&exports[0])?;
    let notes: String = catalog.query_row("SELECT id FROM notes WHERE execution IS NULL", [], |row| row.get(0))?;
    assert_eq!(notes, note.note_id);
    let (directory, termination): (String, i32) =
        catalog.query_row("SELECT directory,termination FROM executions WHERE id='execution'", [], |row| Ok((row.get(0)?, row.get(1)?)))?;
    assert_eq!(directory, "executions/01 execution/");
    assert_eq!(termination, Termination::NotRun as i32);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn sealing_as_not_run_refuses_started_evidence() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store
        .append(
            "execution",
            Evidence {
                kind: "started".into(),
                ..Default::default()
            },
        )
        .await?;
    assert!(store.seal_unstarted("execution", Default::default()).await.is_err());
    assert_eq!(store.cut("execution")?.state, ExecutionState::Open);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn heat_strips_keep_evenly_spaced_instants_within_their_budget() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct HeatRow {
        #[prost(double, tag = "1")]
        value: f64,

        #[prost(uint64, tag = "2")]
        cell: u64,

        #[prost(string, tag = "3")]
        facet: String,
    }
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    catalog.types.as_mut().unwrap().file[0].message_type[0].field =
        [("value", Type::Double), ("cell", Type::Uint64), ("facet", Type::String)]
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
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;

    // Scan Four Cells Every Second for 500 Seconds, Far More Instants Than Ten Fit
    let samples = (0..500i64)
        .flat_map(|second| {
            (0..4).map(move |cell| Sample {
                stream: "readings".into(),
                source_ns: second * 1_000_000_000,
                row: HeatRow {
                    value: second as f64,
                    cell,
                    facet: "a".into(),
                }
                .encode_to_vec(),
                ..Default::default()
            })
        })
        .collect::<Vec<_>>();
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let window = NumericWindow {
        start_ns: 0,
        end_ns: 499_000_000_000,
        ..numeric(store.cut("execution")?.frontier)
    };
    let request = KindWindow {
        window,
        x: Some("cell"),
        z: None,
        color: None,
        group: Some("facet"),
        limit: 40,
    };
    let (frame, _, _) = store.heat_strip_window(request, Reduction::Last)?;
    assert!(frame.point_count <= 40);
    let seconds = frame.series[0]
        .instants
        .iter()
        .map(|instant| instant.parse::<prost_types::Timestamp>().unwrap().seconds)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    assert_eq!((seconds.first(), seconds.last()), (Some(&0), Some(&499)), "{seconds:?}");
    assert!((5..=10).contains(&seconds.len()), "{seconds:?}");
    assert!(seconds.windows(2).all(|pair| pair[1] - pair[0] <= 3 * 499 / 8), "{seconds:?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn heat_strip_samples_reduce_only_tied_instants_and_keep_facet_categories() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct HeatRow {
        #[prost(double, optional, tag = "1")]
        value: Option<f64>,

        #[prost(uint64, tag = "2")]
        cell: u64,

        #[prost(string, tag = "3")]
        facet: String,
    }
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let file = &mut catalog.types.as_mut().unwrap().file[0];
    file.syntax = Some("proto2".into());
    file.message_type[0].field = [("value", Type::Double), ("cell", Type::Uint64), ("facet", Type::String)]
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
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    let large = 9_007_199_254_740_992u64;
    for (cell, facet, value, time) in [
        (10, "a", Some(1.0), 1),
        (2, "a", Some(4.0), 5),
        (2, "a", Some(8.0), 3),
        (2, "a", Some(8.0), 4),
        (2, "a", Some(6.0), 5),
        (10, "b", None, 6),
        (large, "a", Some(2.0), 7),
        (large + 1, "a", Some(3.0), 8),
        (10, "b", Some(f64::NAN), 9),
        (0, "a", Some(9.0), 10),
        (1, "", Some(9.0), 11),
    ] {
        store
            .append_samples(
                "execution",
                &[Sample {
                    stream: "readings".into(),
                    source_ns: time * 1_000_000_000,
                    row: HeatRow { value, cell, facet: facet.into() }.encode_to_vec(),
                    ..Default::default()
                }],
            )
            .await?;
    }
    store.flush().await?;
    let cut = store.cut("execution")?;
    let binding = || KindWindow {
        window: numeric_at(cut.frontier),
        x: Some("cell"),
        z: None,
        color: None,
        group: Some("facet"),
        limit: 8,
    };
    for (reducer, expected) in [(Reduction::Last, 6.0), (Reduction::Max, 6.0), (Reduction::Mean, 5.0), (Reduction::Count, 2.0)] {
        let (frame, count, groups) = store.heat_strip_window(binding(), reducer)?;
        assert_eq!(count, 7);
        assert_eq!(groups, vec![("a".into(), 7), ("b".into(), 0)]);
        assert_eq!(frame.point_count, 8);
        assert_eq!(
            frame.series[0]
                .x
                .iter()
                .map(|v| match v.kind {
                    Some(value::Kind::UnsignedInteger(v)) => v,
                    _ => panic!("typed cell"),
                })
                .collect::<Vec<_>>(),
            vec![2, 2, 2, 10, large, large + 1]
        );
        assert_eq!(frame.series[0].y[2].value, Some(expected));
        assert_eq!(frame.series[0].instants[..3], [3, 4, 5].map(|seconds| prost_types::Timestamp { seconds, nanos: 0 }.to_string()));
        assert_eq!(
            frame.series[1].x,
            vec![
                model::Value {
                    kind: Some(value::Kind::UnsignedInteger(10))
                };
                2
            ]
        );
        assert!(frame.series[1].y.iter().all(|v| v.value.is_none()));
        assert_eq!(frame.series[1].instants, [6, 9].map(|seconds| prost_types::Timestamp { seconds, nanos: 0 }.to_string()));
    }
    // Fewer Cells Than Groups Keep Fewer Instants Instead of Refusing the Strip.
    assert!(store.heat_strip_window(KindWindow { limit: 7, ..binding() }, Reduction::Last)?.0.point_count <= 7);
    let (frame, count, _) = store.heat_strip_window(
        KindWindow {
            window: NumericWindow {
                end_ns: 4_000_000_000,
                ..numeric_at(cut.frontier)
            },
            ..binding()
        },
        Reduction::Last,
    )?;
    assert_eq!(count, 3);
    assert_eq!(frame.series[0].y[0].value, Some(8.0));
    let (frame, count, _) = store.heat_strip_window(
        KindWindow {
            window: NumericWindow {
                start_ns: 6_000_000_000,
                end_ns: 6_000_000_000,
                ..numeric_at(cut.frontier)
            },
            ..binding()
        },
        Reduction::Count,
    )?;
    assert_eq!(count, 0);
    assert_eq!(frame.series.len(), 1);
    assert_eq!(frame.series[0].y[0].value, None);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn heat_strip_projection_applies_filters_cuts_and_indexed_source_bounds() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(6);
    for (index, sample) in samples.iter_mut().enumerate() {
        sample.source_ns = index as i64 * 86_400_000_000_000;
    }
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let cut = store.cut("execution")?;
    let source = FieldReference::new("readings");
    let request = PlotRequest {
        stream: "readings".into(),
        y_expressions: vec![source.field("value") * 2.0],
        cell_expression: Some(source.field("value")),
        facet_expression: Some(source.field("label")),
        filters: vec![PlotFilter {
            expression: Some(source.field("value")),
            operator: FilterOperator::Gt as i32,
            value: Some(model::Value {
                kind: Some(value::Kind::UnsignedInteger(1)),
            }),
        }],
        ..Default::default()
    };
    let selected = store.plot_selection(&cut, &request)?;
    assert_eq!(store.plot_source_bounds(&cut, 0, cut.frontier)?, Some((0, 5 * 86_400_000_000_000)));
    assert_eq!(store.plot_source_bounds(&cut, BASE + 1, BASE + 4)?, Some((86_400_000_000_000, 3 * 86_400_000_000_000)));
    let Some(data_expression::Kind::Stream(value)) = selected.request.y_expressions[0].kind.as_ref() else { panic!("projected value") };
    let (frame, count, groups) = store.heat_strip_window(
        KindWindow {
            window: NumericWindow { field: &value.field, ..numeric(5) },
            x: Some("value"),
            z: None,
            color: None,
            group: Some("label"),
            limit: 9,
        },
        Reduction::Last,
    )?;
    assert_eq!(count, 3);
    assert_eq!(groups.len(), 3);
    let mut values = frame.series.iter().flat_map(|c| c.y.iter().filter_map(|y| y.value)).collect::<Vec<_>>();
    values.sort_by(f64::total_cmp);
    assert_eq!(values, vec![4.0, 6.0, 8.0]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn grouped_categories_preserve_durable_last_and_explicit_pie_totals() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(2);
    for (sample, (value, source_ns)) in samples.iter_mut().zip([(4, 20), (8, 10)]) {
        sample.row = Row { value, label: "group".into() }.encode_to_vec();
        sample.source_ns = source_ns;
    }
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let cut = store.cut("execution")?;
    let request = || KindWindow {
        window: numeric_at(cut.frontier),
        x: Some("label"),
        z: None,
        color: None,
        group: None,
        limit: 8,
    };

    let (category, count, groups) = store.category_window(request(), &[], false)?;
    assert_eq!(count, 2);
    assert_eq!(groups, vec![(String::new(), 2)]);
    assert_eq!(category.series[0].y[0].value, Some(8.0));
    let (heat, _, _) = store.heat_strip_window(request(), Reduction::Last)?;
    assert_eq!(heat.series[0].y.iter().map(|y| y.value).collect::<Vec<_>>(), vec![Some(8.0), Some(4.0)]);
    assert!(store.category_window(request(), &[], true).is_err());
    for (aggregate, expected) in [(Aggregate::Max, 8.0), (Aggregate::Mean, 6.0), (Aggregate::Count, 2.0), (Aggregate::Sum, 12.0)] {
        let (category, count, _) = store.category_window(request(), &[(aggregate, 0.)], true)?;
        assert_eq!(count, 2);
        assert_eq!(category.series[0].y[0].value, Some(expected));
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn narrow_stored_numbers_read_back_exactly_and_summarize_widened() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct Narrow {
        #[prost(int32, tag = "1")]
        value: i32,
        #[prost(string, tag = "2")]
        label: String,
    }

    // A 32-Bit Field Is Stored at Its Declared Width
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    catalog.types.as_mut().unwrap().file[0].message_type[0].field[0].r#type = Some(Type::Int32 as i32);
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    let values = [-7, i32::MAX, 3, i32::MIN, 12];
    let mut samples = fixture::samples(values.len());
    for (sample, value) in samples.iter_mut().zip(values) {
        sample.row = Narrow { value, label: "narrow".into() }.encode_to_vec();
    }
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let through = store.accepted_frontier("execution")?;

    // Samples Decode Back to Their Rows, and Statistics Widen the Values Exactly
    let read = store.sample_window(SampleWindow {
        execution: "execution",
        streams: &["readings".into()],
        fields: &[],
        after: 0,
        through,
        start_ns: i64::MIN,
        end_ns: i64::MAX,
        latest: false,
        limit: NonZeroUsize::new(16).unwrap(),
    })?;
    let decoded =
        read.iter().map(|sample| Narrow::decode(sample.row.as_slice()).map(|row| row.value)).collect::<std::result::Result<Vec<_>, _>>()?;
    assert_eq!(decoded, values);
    let statistics = store.numeric_statistics(&numeric_at(through))?;
    assert_eq!(statistics.count, values.len() as u64);
    let total = values.iter().map(|value| i64::from(*value)).sum::<i64>();
    assert_eq!(statistics.sum, Some(model::Value { kind: Some(value::Kind::Integer(total)) }));
    assert_eq!(
        statistics.min,
        Some(model::Value {
            kind: Some(value::Kind::Integer(i32::MIN.into()))
        })
    );
    let bins = store.numeric_bins(numeric_at(through))?;
    assert_eq!(bins.iter().map(|bin| bin.count).sum::<u64>(), values.len() as u64);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_with_unset_nested_messages_summarize_their_numbers() -> Result<()> {
    #[derive(Clone, PartialEq, Message)]
    struct Inner {
        #[prost(string, tag = "1")]
        store: String,
    }
    #[derive(Clone, PartialEq, Message)]
    struct Nested {
        #[prost(uint64, tag = "1")]
        value: u64,
        #[prost(string, tag = "2")]
        label: String,
        #[prost(message, optional, tag = "3")]
        inner: Option<Inner>,
    }

    // A Row Holding an Unset Message Field Stores It as a Null Struct
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    let file = &mut catalog.types.as_mut().unwrap().file[0];
    file.message_type.push(DescriptorProto {
        name: Some("Inner".into()),
        field: vec![FieldDescriptorProto {
            name: Some("store".into()),
            number: Some(1),
            label: Some(Label::Optional as i32),
            r#type: Some(Type::String as i32),
            ..Default::default()
        }],
        ..Default::default()
    });
    file.message_type[0].field.push(FieldDescriptorProto {
        name: Some("inner".into()),
        number: Some(3),
        label: Some(Label::Optional as i32),
        r#type: Some(Type::Message as i32),
        type_name: Some(".fixture.Inner".into()),
        ..Default::default()
    });
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(1);
    samples[0].row = Nested {
        value: u64::MAX,
        label: "nested".into(),
        inner: None,
    }
    .encode_to_vec();
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let through = store.accepted_frontier("execution")?;

    // Statistics Read the Number Exactly
    let statistics = store.numeric_statistics(&numeric_at(through))?;
    assert_eq!(statistics.count, 1);
    assert_eq!(
        statistics.max,
        Some(model::Value {
            kind: Some(value::Kind::UnsignedInteger(u64::MAX))
        })
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn position_rows_summarize_exactly() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    let mut execution = fixture::execution();
    let mut catalog = Declarations::decode(execution.catalog.as_slice())?;
    catalog.types = Some(prost_types::FileDescriptorSet::decode(dokime_protocol::FILE_DESCRIPTOR_SET)?);
    catalog.streams[0].row = "harmos.model.v1.Position".into();
    execution.catalog = catalog.encode_to_vec();
    store.create(&execution)?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(1);
    samples[0].row = harmos_protocol::model::Position { history: None, sequence: u64::MAX }.encode_to_vec();
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let through = store.accepted_frontier("execution")?;
    let statistics = store.numeric_statistics(&NumericWindow { field: "sequence", ..numeric_at(through) })?;
    assert_eq!(statistics.count, 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn arithmetic_combines_rows_with_whole_run_aggregates() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _attached) = Store::open_attached(root.path()).await?;
    store.create(&fixture::execution())?;
    store.open_stream("execution", "readings")?;
    let mut samples = fixture::samples(5);
    for (sample, value) in samples.iter_mut().zip([1, 2, 3, 4, 10]) {
        sample.row = Row { value, label: "group".into() }.encode_to_vec();
    }
    store.append_samples("execution", &samples).await?;
    store.flush().await?;
    let cut = store.cut("execution")?;
    let value = FieldReference::new("readings").field("value");
    let numbers = |expression: &DataExpression| -> Result<Vec<f64>> {
        let (values, _) = store.document_distinct(&[&cut], expression, None, &[], 0, 16)?;
        let mut numbers = values
            .into_iter()
            .map(|value| match value.kind {
                Some(value::Kind::Number(number)) => number,
                other => panic!("expected a number, got {other:?}"),
            })
            .collect::<Vec<_>>();
        numbers.sort_by(f64::total_cmp);
        Ok(numbers)
    };

    // Each Row Is Offset by the Median of the Whole Run, and Literals Combine on Either Side.
    assert_eq!(numbers(&(value.clone() - value.clone().median()))?, vec![-2.0, -1.0, 0.0, 1.0, 7.0]);
    assert_eq!(numbers(&(2.0 * value.clone() + 1.0))?, vec![3.0, 5.0, 7.0, 9.0, 21.0]);
    assert_eq!(numbers(&((value.clone() - value.clone().mean()) / value.clone().max()))?, vec![-0.3, -0.2, -0.1, 0.0, 0.6]);

    // Arithmetic Over Aggregates Alone Is One Value, for Every Reducer.
    let range = value.clone().max() - value.clone().min();
    assert_eq!(store.document_value(&cut, &range)?.kind, Some(value::Kind::Number(9.0)));
    for (aggregate, expected) in [
        (value.clone().count(), 5.0),
        (value.clone().sum(), 20.0),
        (value.clone().min(), 1.0),
        (value.clone().max(), 10.0),
        (value.clone().mean(), 4.0),
        (value.clone().median(), 3.0),
        (value.clone().percentile(100.0), 10.0),
        (value.clone().first(), 1.0),
        (value.clone().last(), 10.0),
    ] {
        assert_eq!(store.document_value(&cut, &(aggregate - 1.0))?.kind, Some(value::Kind::Number(expected - 1.0)));
    }
    for aggregate in [value.clone().std(), value.clone().rms()] {
        let Some(value::Kind::Number(number)) = store.document_value(&cut, &(aggregate * 0.0))?.kind else { panic!("numeric spread") };
        assert_eq!(number, 0.0);
    }

    // Division by Zero Is a Missing Value, Never an Infinity.
    assert!(numbers(&(value.clone() / 0.0))?.is_empty());
    Ok(())
}
