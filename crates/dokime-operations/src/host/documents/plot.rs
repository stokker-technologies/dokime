/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Document Plot Requests and Presentation

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use super::current::Run;
use crate::host::plots::snapshots::list::numeric;
use crate::{Error, Result};

use dokime_protocol::host::PlotPresentation;
use dokime_protocol::host::PlotReferenceBand;
use dokime_protocol::host::PlotReferenceLine;
use dokime_protocol::host::PlotReferenceValue;
use dokime_protocol::host::plots::PlotRequest;
use dokime_protocol::model::DataExpression;
use dokime_protocol::model::EvidenceScope;
use dokime_protocol::model::ExpressionSource;
use dokime_protocol::model::FieldReference;
use dokime_protocol::model::Plot;
use dokime_protocol::model::PlotFftOptions;
use dokime_protocol::model::PlotFilter;
use dokime_protocol::model::PlotHistogramOptions;
use dokime_protocol::model::PlotKind;
use dokime_protocol::model::Trace;
use dokime_storage::{ExecutionCut, Store};

use dokime_protocol::model::data_expression;
use dokime_protocol::model::labels;

/* === Constants === */

/// The plot kinds whose trace table lets a viewer choose the traces.
pub const TRACED: [PlotKind; 3] = [PlotKind::TimeSeries, PlotKind::Xy, PlotKind::Trajectory];

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn request(plot: &Plot, scope: EvidenceScope) -> Result<PlotRequest> {
    let request = PlotRequest {
        plot_id: plot.metadata.as_ref().map(|metadata| metadata.identifier.clone()),
        plot_type: plot.kind,
        style: plot.style,
        x_scale: plot.x_scale,
        y_scale: plot.y_scale,
        scope: Some(scope),
        x_expression: plot.x.clone(),
        y_expressions: plot.traces.iter().filter_map(|trace| trace.y.clone()).collect(),
        z_expression: plot.traces.iter().find_map(|trace| trace.z.clone()),
        color_expressions: if plot.traces.iter().any(|trace| trace.color.is_some()) {
            plot.traces.iter().filter(|trace| trace.y.is_some()).map(|trace| trace.color.clone().unwrap_or_default()).collect()
        } else {
            Vec::new()
        },
        series_by_expression: plot.series_by.clone(),
        filters: plot
            .filters
            .iter()
            .map(|filter| PlotFilter {
                expression: filter.expression.clone(),
                operator: filter.operator,
                value: filter.value.clone(),
            })
            .collect(),
        marker_record_types: plot.marker_records.clone(),
        unit: Some(plot.unit.clone()),
        max_points: plot.display_points.map(u64::from),
        histogram: plot.histogram_bins.map(|bins| PlotHistogramOptions { bins: bins as u64, ..Default::default() }),
        fft: (plot.kind == PlotKind::FrequencySeries as i32).then_some(PlotFftOptions {
            sample_rate_hz: plot.sample_rate_hz,
            input_samples: plot.input_samples,
            ..Default::default()
        }),
        arrangement: plot.arrangement,
        pareto: plot.pareto,
        hole: plot.hole,
        xy_interval: plot.interval,
        reduction: plot.reduction,
        render: plot.render,
        grid: plot.grid.clone(),
        cell_expression: plot.cell.clone(),
        facet_expression: plot.facet.clone(),
        ..Default::default()
    };
    request.validate_plot_options().map_err(Error::Invalid)?;
    Ok(request)
}

/// The numeric scalar fields of the stream or record a traced plot's first trace reads, which a viewer can add as traces.
pub fn trace_choices(store: &Store, cut: &ExecutionCut, plot: &Plot) -> Result<Vec<DataExpression>> {
    let first = plot.traces.iter().find_map(|trace| source(trace.y.as_ref()?));
    let Some((reference, record)) = first.filter(|_| TRACED.iter().any(|kind| *kind as i32 == plot.kind)) else {
        return Ok(Vec::new());
    };
    let catalog = store.frozen_catalog(&cut.execution.catalog)?;
    let row = catalog
        .message(if record { ExpressionSource::Record(&reference.identifier) } else { ExpressionSource::Stream(&reference.identifier) })
        .zip(catalog.pool.as_ref().and_then(|pool| pool.as_ref().ok()))
        .and_then(|(message, pool)| pool.get_message_by_name(message));
    let mut choices = Plot {
        traces: row
            .iter()
            .flat_map(|row| row.fields())
            .filter(|field| !field.is_list() && !field.is_map() && numeric(&field.kind()))
            .map(|field| {
                let reference = FieldReference {
                    identifier: reference.identifier.clone(),
                    field: field.name().to_owned(),
                };
                let kind = if record { data_expression::Kind::Record(reference) } else { data_expression::Kind::Stream(reference) };
                Trace {
                    y: Some(DataExpression { label: String::new(), kind: Some(kind) }),
                    ..Default::default()
                }
            })
            .collect(),
        ..Default::default()
    };
    catalog.describe(cut.execution.template(), &mut choices);
    let mut choices = choices.traces.into_iter().filter_map(|trace| trace.y).collect::<Vec<_>>();
    for choice in choices.iter_mut().filter(|choice| choice.label.is_empty()) {
        choice.label = source(choice).map(|(reference, _)| labels::title(&reference.field)).unwrap_or_default();
    }
    Ok(choices)
}

/// How a Plot Draws, With Every Reference Line and Band Resolved per Run: Runs Giving It the Same Numbers Share One, Runs
/// That Differ Each Name Theirs, and One Without a Value Is Left Out.
pub(super) fn presentation(store: &Store, runs: &[&Run], plot: &Plot) -> Result<PlotPresentation> {
    let mut reference_lines = Vec::new();
    for line in &plot.reference_lines {
        for ([value], label) in references(store, runs, [&line.value], &line.label)? {
            reference_lines.push(PlotReferenceLine {
                value,
                label: Some(label),
                color: line.color.clone(),
            });
        }
    }
    let mut reference_bands = Vec::new();
    for band in &plot.reference_bands {
        let bounds = [&band.min, &band.max, &band.center, &band.tolerance];
        for ([min, max, center, tolerance], label) in references(store, runs, bounds, &band.label)? {
            reference_bands.push(PlotReferenceBand {
                min,
                max,
                center,
                tolerance,
                label: Some(label),
                color: band.color.clone(),
            });
        }
    }
    Ok(PlotPresentation {
        style: plot.style,
        reference_lines,
        reference_bands,
        fft: (plot.kind == PlotKind::FrequencySeries as i32).then_some(PlotFftOptions {
            sample_rate_hz: plot.sample_rate_hz,
            input_samples: plot.input_samples,
            ..Default::default()
        }),
        histogram: plot.histogram_bins.map(|bins| PlotHistogramOptions { bins: bins as u64, ..Default::default() }),
        ..Default::default()
    })
}

/* === Private Functions === */

/// The Distinct Numbers the Runs Give One Reference's Expressions, in Run Order, Each With Its Label.
fn references<const N: usize>(
    store: &Store, runs: &[&Run], expressions: [&Option<DataExpression>; N], label: &str,
) -> Result<Vec<([Option<PlotReferenceValue>; N], String)>> {
    let mut distinct = Vec::<([Option<f64>; N], Vec<&str>)>::new();
    'runs: for run in runs {
        let mut values = [None; N];
        for (value, expression) in values.iter_mut().zip(expressions) {
            if let Some(expression) = expression {
                *value = store.document_number(&run.cut, expression)?;
                if value.is_none() {
                    continue 'runs;
                }
            }
        }
        match distinct.iter_mut().find(|(known, _)| *known == values) {
            Some((_, names)) => names.push(&run.label),
            None => distinct.push((values, vec![&run.label])),
        }
    }
    let differ = distinct.len() > 1;
    Ok(distinct
        .into_iter()
        .map(|(values, names)| {
            let names = match names.as_slice() {
                _ if !differ => String::new(),
                [name] => (*name).to_owned(),
                [name, others @ ..] => format!("{name} and {} More", others.len()),
                [] => String::new(),
            };
            let label = match (label, names.as_str()) {
                (label, "") => label.to_owned(),
                ("", names) => names.to_owned(),
                (label, names) => format!("{label} ({names})"),
            };
            let value = |constant: f64| PlotReferenceValue {
                constant: Some(constant),
                expression: None,
            };
            (values.map(|number| number.map(value)), label)
        })
        .collect())
}

/// The stream or record field an expression reads through its aggregates and transforms, and whether it is a record.
fn source(expression: &DataExpression) -> Option<(&FieldReference, bool)> {
    match expression.kind.as_ref()? {
        data_expression::Kind::Stream(reference) => Some((reference, false)),
        data_expression::Kind::Record(reference) => Some((reference, true)),
        data_expression::Kind::Aggregate(aggregate) => source(aggregate.input.as_deref()?),
        data_expression::Kind::Transform(transform) => source(transform.input.as_deref()?),
        data_expression::Kind::Arithmetic(_) => expression.per_row_operands().find_map(source),
        _ => None,
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{presentation, request};
    use crate::host::documents::current::Run;
    use crate::host::plots::snapshots::list::snapshots_at;
    use dokime_protocol::host::evidence::RecordsAppendRequest;
    use dokime_protocol::host::plots::plot_analysis_result;
    use dokime_protocol::host::{ExecutionOutcome, UnevaluatedOutcome, execution_outcome};
    use dokime_protocol::model::{
        Aggregate, AggregateExpression, DataExpression, DocumentFilter, EvidenceScope, FieldReference, FilterOperator, Import, Metadata,
        Origin, Parameter, Plot, PlotFilter, PlotKind, PluginRun, RecordContract, RecordContracts, ReferenceBand, ReferenceLine, Suite,
        Suites, Termination, TestCase, TestCaseTemplate, TransformExpression, Value, data_expression, origin, transform_expression, value,
    };
    use dokime_storage::{Evidence, Execution, Sample, Store};
    use harmos_protocol::model::{Declarations, StreamDeclaration};
    use prost::Message;
    use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet, field_descriptor_proto::Type};

    #[derive(Clone, PartialEq, Message)]
    struct Row {
        #[prost(uint64, tag = "1")]
        value: u64,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Status {
        #[prost(string, tag = "1")]
        event: String,
    }

    async fn fixture() -> ((tempfile::TempDir, dokime_storage::Attached), Store, DataExpression) {
        let root = tempfile::tempdir().unwrap();
        let (store, attached) = Store::open_attached(root.path()).await.unwrap();
        let contracts = RecordContracts {
            records: ["connected", "disconnected"]
                .into_iter()
                .map(|identifier| RecordContract {
                    metadata: Some(Metadata {
                        identifier: identifier.into(),
                        ..Default::default()
                    }),
                    message: "plots.Row".into(),
                    ..Default::default()
                })
                .collect(),
        };
        let mut catalog = Declarations {
            types: Some(FileDescriptorSet {
                file: vec![FileDescriptorProto {
                    name: Some("plots.proto".into()),
                    package: Some("plots".into()),
                    syntax: Some("proto3".into()),
                    message_type: vec![DescriptorProto {
                        name: Some("Row".into()),
                        field: vec![FieldDescriptorProto {
                            name: Some("value".into()),
                            number: Some(1),
                            r#type: Some(Type::Uint64 as i32),
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
            }),
            sections: vec![Default::default()],
            ..Default::default()
        };
        catalog.sections[0].r#type = "dokime.model.v1.RecordContracts".into();
        catalog.sections[0].payload = contracts.encode_to_vec();
        store
            .create(&Execution {
                identifier: "execution".into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                catalog: catalog.encode_to_vec(),
                ..Default::default()
            })
            .unwrap();
        for (record, seconds, value) in [
            ("connected", 1, 1),
            ("disconnected", 2, 1),
            ("connected", 4, 1),
            ("disconnected", 86406, 1),
            ("connected", 86410, 1),
            ("disconnected", 172812, 2),
            ("connected", 172814, 2),
            ("disconnected", 259216, 2),
            ("connected", 259222, 2),
        ] {
            store
                .append(
                    "execution",
                    Evidence {
                        kind: format!("record:{record}"),
                        source_ns: seconds * 1_000_000_000,
                        payload: RecordsAppendRequest {
                            payload: Row { value }.encode_to_vec(),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Transform(Box::new(TransformExpression {
                input: Some(Box::new(DataExpression {
                    kind: Some(data_expression::Kind::Record(FieldReference {
                        identifier: "connected".into(),
                        field: String::new(),
                    })),
                    ..Default::default()
                })),
                kind: Some(transform_expression::Kind::TimeBetween("disconnected".into())),
            }))),
            ..Default::default()
        };
        ((root, attached), store, expression)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn telemetry_at_status_filters_preserve_record_rows_live_and_sealed() {
        let (_root, store, _) = fixture().await;
        let mut execution = store.cut("execution").unwrap().execution;
        execution.identifier = "sampled-execution".into();
        let mut catalog = Declarations::decode(execution.catalog.as_slice()).unwrap();
        catalog.types.as_mut().unwrap().file[0].message_type.push(DescriptorProto {
            name: Some("Status".into()),
            field: vec![FieldDescriptorProto {
                name: Some("event".into()),
                number: Some(1),
                r#type: Some(Type::String as i32),
                ..Default::default()
            }],
            ..Default::default()
        });
        let contracts = RecordContracts {
            records: vec![RecordContract {
                metadata: Some(Metadata {
                    identifier: "status".into(),
                    ..Default::default()
                }),
                message: "plots.Status".into(),
                ..Default::default()
            }],
        };
        catalog.sections[0].payload = contracts.encode_to_vec();
        catalog.streams.push(StreamDeclaration {
            id: "readings".into(),
            row: "plots.Row".into(),
            ..Default::default()
        });
        execution.catalog = catalog.encode_to_vec();
        store.create(&execution).unwrap();
        store.open_stream("sampled-execution", "readings").unwrap();
        for (seconds, value) in [(1, 10), (2, 20), (2, 25), (3, 30)] {
            store
                .append_samples(
                    "sampled-execution",
                    &[Sample {
                        stream: "readings".into(),
                        source_ns: seconds * 1_000_000_000,
                        row: Row { value }.encode_to_vec(),
                        ..Default::default()
                    }],
                )
                .await
                .unwrap();
        }
        store.flush().await.unwrap();
        for (seconds, event) in
            [(0, "disconnected"), (1, "connected"), (2, "disconnected"), (2, "connected"), (4, "disconnected"), (5, "connected")]
        {
            store
                .append(
                    "sampled-execution",
                    Evidence {
                        kind: "record:status".into(),
                        source_ns: seconds * 1_000_000_000,
                        payload: RecordsAppendRequest {
                            payload: Status { event: event.into() }.encode_to_vec(),
                            ..Default::default()
                        }
                        .encode_to_vec(),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
        }
        let sampled = FieldReference::new("readings").field("value").at("status", None);
        for sealed in [false, true] {
            if sealed {
                store.close_streams("sampled-execution").unwrap();
                store
                    .close(
                        "sampled-execution",
                        Termination::Completed,
                        ExecutionOutcome {
                            attribution: Some(execution_outcome::Attribution::NotEvaluated(UnevaluatedOutcome::default())),
                        },
                    )
                    .await
                    .unwrap();
                store.seal("sampled-execution", Default::default()).unwrap();
            }
            let cut = store.cut("sampled-execution").unwrap();
            let details = store.document_value(&cut, &sampled.clone().detail("event").count()).unwrap();
            assert_eq!(details.kind, Some(value::Kind::Integer(5)));
            // The Record's Own Field Filters the Records a Sampled Value Is Taken At.
            for event_of in [sampled.clone().detail("event"), FieldReference::new("status").record("event")] {
                for (event, distances) in [("disconnected", vec![25.0, 30.0]), ("connected", vec![10.0, 25.0, 30.0])] {
                    let filter = DocumentFilter {
                        expression: Some(event_of.clone()),
                        operator: FilterOperator::Eq as i32,
                        value: Some(Value {
                            kind: Some(value::Kind::Text(event.into())),
                        }),
                    };
                    let plot = Plot {
                        kind: PlotKind::Histogram as i32,
                        x: Some(sampled.clone()),
                        histogram_bins: Some(2),
                        filters: vec![filter.clone()],
                        ..Default::default()
                    };
                    let scope = EvidenceScope {
                        execution_id: Some("sampled-execution".into()),
                        ..Default::default()
                    };
                    let envelopes = snapshots_at(&store, &cut, vec![request(&plot, scope).unwrap()], 128, 0, "epoch").await.unwrap();
                    let Some(plot_analysis_result::Kind::Histogram(histogram)) = envelopes[0]
                        .payload
                        .as_ref()
                        .unwrap()
                        .analysis
                        .as_ref()
                        .and_then(|a| a.result.as_ref())
                        .and_then(|r| r.kind.as_ref())
                    else {
                        panic!("Missing Histogram")
                    };
                    assert_eq!(histogram.series[0].count, distances.len() as u64);
                    assert_eq!(histogram.series[0].bins.iter().map(|bin| bin.count).sum::<u64>(), distances.len() as u64);
                    let filtered = [PlotFilter {
                        expression: filter.expression,
                        operator: filter.operator,
                        value: filter.value,
                    }];
                    let sum = store.document_value_filtered(&cut, &sampled.clone().sum(), &filtered).unwrap();
                    assert_eq!(sum.kind, Some(value::Kind::UnsignedInteger(distances.iter().sum::<f64>() as u64)));
                    let plot = Plot {
                        kind: PlotKind::TimeSeries as i32,
                        traces: vec![dokime_protocol::model::Trace {
                            y: Some(sampled.clone().per_case()),
                            ..Default::default()
                        }],
                        filters: plot.filters,
                        ..Default::default()
                    };
                    let scope = EvidenceScope {
                        execution_id: Some("sampled-execution".into()),
                        ..Default::default()
                    };
                    let envelopes = snapshots_at(&store, &cut, vec![request(&plot, scope).unwrap()], 128, 0, "epoch").await.unwrap();
                    let frame = envelopes[0].payload.as_ref().unwrap().frame.as_ref().unwrap();
                    let values = frame.series[0].y.iter().filter_map(|value| value.value).collect::<Vec<_>>();
                    assert_eq!(values, distances);
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn references_follow_the_parameters_of_each_run() {
        let (_root, store, _) = fixture().await;
        let parameter = |identifier: &str| DataExpression {
            label: String::new(),
            kind: Some(data_expression::Kind::Parameter(identifier.into())),
        };
        let template = TestCaseTemplate {
            metadata: Some(Metadata::new("supply", "Supply")),
            parameters: ["nominal", "ceiling"]
                .map(|identifier| Parameter {
                    metadata: Some(Metadata::new(identifier, "Declared")),
                    unit: "V".into(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        let mut catalog = Declarations::decode(store.cut("execution").unwrap().execution.catalog.as_slice()).unwrap();
        catalog.sections.push(Default::default());
        let section = catalog.sections.last_mut().unwrap();
        section.r#type = "dokime.model.v1.Suites".into();
        section.payload = Suites {
            suites: vec![Suite {
                templates: vec![template],
                ..Default::default()
            }],
        }
        .encode_to_vec();
        let runs = [("a", 5.0, None), ("b", 12.0, Some(13.0)), ("c", 12.0, Some(13.0)), ("d", 12.0, None)].map(|(id, nominal, ceiling)| {
            let values = [("nominal", Some(nominal)), ("ceiling", ceiling)];
            let case = TestCase {
                parameters: values.into_iter().filter_map(|(name, value)| Some((name.into(), value?.into()))).collect(),
                ..Default::default()
            };
            let run = PluginRun {
                plugin: "fixture".into(),
                template: "supply".into(),
                digest: vec![1],
                started_at: Some(Default::default()),
                test_case: Some(case),
            };
            let execution = Execution {
                identifier: id.into(),
                cycle: "cycle".into(),
                origin: Some(Origin { kind: Some(origin::Kind::PluginRun(run)) }),
                catalog: catalog.encode_to_vec(),
                ..Default::default()
            };
            store.create(&execution).unwrap();
            Run {
                cut: store.cut(id).unwrap(),
                label: format!("Supply {id}"),
            }
        });
        let runs = runs.iter().collect::<Vec<_>>();
        let mut plot = Plot {
            reference_bands: vec![ReferenceBand {
                center: Some(parameter("nominal")),
                tolerance: Some(parameter("nominal") * 0.5),
                label: "Allowed".into(),
                ..Default::default()
            }],
            reference_lines: [parameter("ceiling"), parameter("ceiling") - 1.0]
                .map(|value| ReferenceLine {
                    value: Some(value),
                    label: "Ceiling".into(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        let bands = |runs: &[&Run]| {
            let bands = presentation(&store, runs, &plot).unwrap().reference_bands.into_iter();
            bands.map(|band| (band.label.unwrap(), band.center.unwrap().constant, band.tolerance.unwrap().constant)).collect::<Vec<_>>()
        };
        // Runs That Agree Share One Band Under Its Own Label; Runs That Differ Each Name Theirs.
        assert_eq!(bands(&runs[1..]), [("Allowed".into(), Some(12.0), Some(6.0))]);
        assert_eq!(
            bands(&runs),
            [("Allowed (Supply a)".into(), Some(5.0), Some(2.5)), ("Allowed (Supply b and 2 More)".into(), Some(12.0), Some(6.0))]
        );
        // A Run That Leaves an Optional Parameter Empty Draws No Line for It.
        let lines = |runs: &[&Run]| {
            let lines = presentation(&store, runs, &plot).unwrap().reference_lines.into_iter();
            lines.map(|line| (line.label.unwrap(), line.value.unwrap().constant)).collect::<Vec<_>>()
        };
        assert_eq!(lines(&runs), [("Ceiling".into(), Some(13.0)), ("Ceiling".into(), Some(12.0))]);
        assert_eq!(lines(&runs[..1]), []);
        let frozen = store.frozen_catalog(&runs[0].cut.execution.catalog).unwrap();
        assert_eq!(frozen.unit(Some("supply"), &parameter("nominal")), "V");
        assert_eq!(frozen.unit(Some("other"), &parameter("nominal")), "");
        plot.reference_lines[0].value = Some(parameter("missing"));
        assert!(presentation(&store, &runs, &plot).unwrap_err().to_string().contains("Declare the Parameter missing"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn record_only_plots_render_intervals_without_a_stream() {
        let (_root, store, expression) = fixture().await;
        let cut = store.cut("execution").unwrap();
        assert!(store.stream_names("execution").unwrap().is_empty());
        let scope = EvidenceScope {
            execution_id: Some("execution".into()),
            ..Default::default()
        };
        let histogram = Plot {
            kind: PlotKind::Histogram as i32,
            x: Some(expression.clone()),
            histogram_bins: Some(2),
            ..Default::default()
        };
        let temporal = Plot {
            kind: PlotKind::TimeSeries as i32,
            traces: vec![dokime_protocol::model::Trace {
                y: Some(expression.clone()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let boxes = Plot {
            kind: PlotKind::BoxPlot as i32,
            traces: vec![dokime_protocol::model::Trace {
                y: Some(expression.clone()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let categories = Plot {
            kind: PlotKind::Bar as i32,
            x: Some(DataExpression {
                kind: Some(data_expression::Kind::Record(FieldReference {
                    identifier: "connected".into(),
                    field: "value".into(),
                })),
                ..Default::default()
            }),
            traces: vec![dokime_protocol::model::Trace {
                y: Some(DataExpression {
                    kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                        input: Some(Box::new(expression)),
                        kind: Aggregate::Sum as i32,
                        ..Default::default()
                    }))),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(super::trace_choices(&store, &cut, &temporal).unwrap(), vec![categories.x.clone().unwrap().label("Value")]);
        let requests = [&histogram, &temporal, &boxes, &categories].into_iter().map(|plot| request(plot, scope.clone()).unwrap()).collect();
        let envelopes = snapshots_at(&store, &cut, requests, 128, 0, "epoch").await.unwrap();
        let payload = envelopes[0].payload.as_ref().unwrap();
        let Some(plot_analysis_result::Kind::Histogram(histogram)) =
            payload.analysis.as_ref().and_then(|a| a.result.as_ref()).and_then(|r| r.kind.as_ref())
        else {
            panic!("missing histogram")
        };
        assert_eq!(envelopes[0].diagnostics.as_ref().unwrap().raw_point_count, 4);
        assert_eq!(histogram.series[0].count, 4);
        let bins = histogram.series[0].bins.iter().map(|bin| (bin.lower, bin.upper, bin.count)).collect::<Vec<_>>();
        assert_eq!(bins, vec![(2.0, 4.0, 2), (4.0, 6.0, 2)]);
        let frame = envelopes[1].payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(frame.time, vec![4.0, 86410.0, 172814.0, 259222.0]);
        assert_eq!(frame.series[0].y.iter().map(|value| value.value).collect::<Vec<_>>(), vec![Some(2.0), Some(4.0), Some(2.0), Some(6.0)]);
        assert_eq!(envelopes[2].diagnostics.as_ref().unwrap().raw_point_count, 4);
        let frame = envelopes[3].payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(frame.series[0].y.iter().map(|value| value.value).collect::<Vec<_>>(), vec![Some(6.0), Some(8.0)]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stream_document_plots_match_stream_column_requests() {
        let (_root, store, _) = fixture().await;
        let mut execution = store.cut("execution").unwrap().execution;
        execution.identifier = "stream-execution".into();
        let mut catalog = Declarations::decode(execution.catalog.as_slice()).unwrap();
        catalog.streams.push(StreamDeclaration {
            id: "readings".into(),
            row: "plots.Row".into(),
            ..Default::default()
        });
        execution.catalog = catalog.encode_to_vec();
        store.create(&execution).unwrap();
        store.open_stream("stream-execution", "readings").unwrap();
        for (index, value) in [2, 4, 2, 6].into_iter().enumerate() {
            store
                .append_samples(
                    "stream-execution",
                    &[Sample {
                        stream: "readings".into(),
                        source_ns: index as i64 * 1_000_000_000,
                        row: Row { value }.encode_to_vec(),
                        ..Default::default()
                    }],
                )
                .await
                .unwrap();
        }
        store.flush().await.unwrap();
        let cut = store.cut("stream-execution").unwrap();
        let plot = Plot {
            kind: PlotKind::TimeSeries as i32,
            traces: vec![dokime_protocol::model::Trace {
                y: Some(FieldReference::new("readings").field("value")),
                ..Default::default()
            }],
            ..Default::default()
        };
        let request = request(
            &plot,
            EvidenceScope {
                execution_id: Some("stream-execution".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let mut columns = request.clone();
        columns.stream = "readings".into();
        columns.y_expressions.clear();
        columns.y_keys = vec!["value".into()];
        let envelopes = snapshots_at(&store, &cut, vec![request, columns], 128, 0, "epoch").await.unwrap();
        assert_eq!(envelopes[0].payload, envelopes[1].payload);
        let frame = envelopes[0].payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(frame.time, vec![0.0, 1.0, 2.0, 3.0]);
        assert_eq!(frame.series[0].y.iter().map(|value| value.value).collect::<Vec<_>>(), vec![Some(2.0), Some(4.0), Some(2.0), Some(6.0)]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn plots_without_stored_bindings_are_refused() {
        let (_root, store, _) = fixture().await;
        let cut = store.cut("execution").unwrap();
        let plot = Plot {
            traces: vec![dokime_protocol::model::Trace {
                y: Some(DataExpression {
                    kind: Some(data_expression::Kind::Literal(Value { kind: Some(value::Kind::Number(2.0)) })),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };
        let request = request(&plot, EvidenceScope::default()).unwrap();
        assert!(store.plot_selection(&cut, &request).is_err());
        assert!(store.plot_selection(&cut, &Default::default()).is_err());
    }

    #[test]
    fn each_trace_colours_only_its_own_points() {
        let column = |field: &str| FieldReference::new("readings").field(field);
        let trace = |y: &str, color: Option<&str>| dokime_protocol::model::Trace {
            y: Some(column(y)),
            color: color.map(column),
            ..Default::default()
        };
        let plot = |traces| Plot { traces, ..Default::default() };
        let colored = request(&plot(vec![trace("north", None), trace("south", Some("speed"))]), EvidenceScope::default()).unwrap();
        assert_eq!(colored.color_expressions, vec![DataExpression::default(), column("speed")]);
        let plain = request(&plot(vec![trace("north", None)]), EvidenceScope::default()).unwrap();
        assert!(plain.color_expressions.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn heat_strip_sample_snapshots_retain_history_and_freeze_the_captured_cut() {
        let (_root, store, _) = fixture().await;
        let input = DataExpression {
            kind: Some(data_expression::Kind::Record(FieldReference {
                identifier: "connected".into(),
                field: "value".into(),
            })),
            ..Default::default()
        };
        let cells = DataExpression {
            kind: Some(data_expression::Kind::Literal(Value {
                kind: Some(value::Kind::UnsignedInteger(6)),
            })),
            ..Default::default()
        };
        let plot = dokime_protocol::documents::HeatStrip {
            y: vec![dokime_protocol::documents::Trace::from(input)],
            cells: Some(cells),
            ..Default::default()
        }
        .into();
        let binding = request(
            &plot,
            EvidenceScope {
                execution_id: Some("execution".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let cut = store.cut("execution").unwrap();
        let captured = snapshots_at(&store, &cut, vec![binding.clone()], 128, 0, "epoch").await.unwrap();
        let frame = captured[0].payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(frame.series.len(), 1);
        assert_eq!(
            frame.series[0].x,
            vec![
                Value {
                    kind: Some(value::Kind::UnsignedInteger(6))
                };
                5
            ]
        );
        assert_eq!(
            frame.series[0].y.iter().map(|number| number.value).collect::<Vec<_>>(),
            vec![Some(1.0), Some(1.0), Some(1.0), Some(2.0), Some(2.0)]
        );
        assert_eq!(
            frame.series[0].instants,
            [1, 4, 86410, 172814, 259222].map(|seconds| prost_types::Timestamp { seconds, nanos: 0 }.to_string())
        );
        store
            .append(
                "execution",
                Evidence {
                    kind: "record:connected".into(),
                    source_ns: 300_000_000_000_000,
                    payload: RecordsAppendRequest {
                        payload: Row { value: 3 }.encode_to_vec(),
                        ..Default::default()
                    }
                    .encode_to_vec(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let latest = store.cut("execution").unwrap();
        let live = snapshots_at(&store, &latest, vec![binding.clone()], 128, 0, "epoch").await.unwrap();
        let live = live[0].payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(live.series[0].y.len(), 6);
        assert_eq!(live.series[0].y[5].value, Some(3.0));
        let frozen = snapshots_at(&store, &cut, vec![binding.clone()], 128, 0, "epoch").await.unwrap();
        assert_eq!(frozen[0].payload, captured[0].payload);
        let mut window = binding;
        window.viewport = Some(dokime_protocol::host::plots::PlotWindow { from: 0.0, to: 10.0 });
        let selected = snapshots_at(&store, &latest, vec![window], 128, 0, "epoch").await.unwrap();
        let selected = selected[0].payload.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(selected.series[0].instants, [1, 4].map(|seconds| prost_types::Timestamp { seconds, nanos: 0 }.to_string()));
    }
}
