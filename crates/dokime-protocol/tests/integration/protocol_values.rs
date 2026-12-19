/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Verify Protocol Values and Their Wire Forms.

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::BTreeMap;

// Third Party Imports
use harmos_protocol::host::{PluginPlacement, PluginRemote, PluginValue, plugin_placement};
use harmos_protocol::model::{Callers, Declarations, OperationContract, OperationPolicy, Visibility};
use harmos_protocol::schema::method_callers;
use heck::AsSnakeCase;
use prost::Message;
use prost_reflect::{DynamicMessage, ReflectMessage};
use prost_types::{Duration, Timestamp};

// Local Imports
use dokime_protocol::documents;
use dokime_protocol::host::{
    CasesCreateRequest, CasesCreateResponse, EvaluatedOutcome, ExecutionDetail, ExecutionOutcome, ExecutionsGetResponse, PlannedCase,
    PluginsCreateRequest, RegisteredSelection, RegisteredSelectionParametersEntry, ResultStatus, SelectionPlan, SelectionValues,
    execution_outcome,
};
use dokime_protocol::model::{
    self, ArithmeticOperator, BarArrangement, ContourRender, DataExpression, FieldReference, GridAxisEntry, Origin, PlotKind, PluginRun,
    Reduction, Step, TestCase, Value, XyInterval, card, data_expression, origin, value,
};
use dokime_protocol::plugin::{StepsExecuteRequest, StepsExecuteResponse};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[test]
fn embedded_export_contains_every_import() {
    let sources = dokime_protocol::SOURCES.iter().copied().collect::<BTreeMap<_, _>>();
    for file in dokime_protocol::descriptor_pool().files() {
        assert!(sources.contains_key(file.name()), "Export Protocol: Missing {}", file.name());
        for dependency in &file.file_descriptor_proto().dependency {
            assert!(sources.contains_key(dependency.as_str()), "Export Protocol: Missing Import {dependency}");
        }
    }
}

#[test]
fn plot_kind_validation_rejects_retired_and_undeclared_values() {
    for (name, number) in [
        ("GROUPED_BAR", 3),
        ("STACKED_BAR", 4),
        ("DONUT", 6),
        ("PARETO", 7),
        ("XY_INTERVAL", 9),
        ("HEATMAP", 11),
        ("XY_VALUE_HEATMAP", 12),
        ("WIFI_CHANNEL_OCCUPANCY", 13),
        ("BOX_SUMMARY", 16),
        ("AGGREGATE_TABLE", 17),
        ("UNSPECIFIED", 0),
        ("UNKNOWN", i32::MAX),
    ] {
        assert!(PlotKind::parse_name(name).is_err());
        assert!(PlotKind::parse_name(&format!("PLOT_KIND_{name}")).is_err());
        assert!(PlotKind::from_declared_number(number).is_err());
    }
    for kind in [PlotKind::Contour, PlotKind::GridChart, PlotKind::BoxPlot] {
        assert_eq!(PlotKind::parse_name(kind.as_str_name()), Ok(kind));
        assert_eq!(PlotKind::from_declared_number(kind as i32), Ok(kind));
    }
}

#[test]
fn composed_plot_values_produce_canonical_document_messages() {
    let scan = FieldReference::new("scan");
    let surface = documents::Contour {
        label: "Temperature Map".into(),
        x: Some(scan.field("position_x")),
        y: vec![documents::Trace {
            z: Some(scan.field("temperature") * 1.0),
            ..documents::Trace::from(scan.field("position_y"))
        }],
        unit: "°C".into(),
        reduction: Some(Reduction::Mean),
        render: ContourRender::Bands,
        ..Default::default()
    };
    let message = model::Plot::from(surface.clone());
    assert_eq!(message.kind, PlotKind::Contour as i32);
    let [trace] = message.traces.as_slice() else { panic!("one contour trace") };
    assert_eq!(trace.y, Some(scan.field("position_y")));
    let data_expression::Kind::Arithmetic(arithmetic) = trace.z.as_ref().unwrap().kind.as_ref().unwrap() else { panic!("typed scale") };
    assert_eq!(arithmetic.operator, ArithmeticOperator::Multiply as i32);
    assert_eq!(arithmetic.left.as_deref(), Some(&scan.field("temperature")));
    assert_eq!(arithmetic.right.as_deref(), Some(&DataExpression::from(1.0)));
    let entry = |key: &str, label: &str| GridAxisEntry {
        key: key.into(),
        label: label.into(),
        order: 0,
        group: None,
    };
    let grid = documents::GridChart {
        label: "Sensor Grid".into(),
        y: vec![documents::Trace::from(scan.field("value"))],
        reduction: Some(Reduction::Max),
        grid: Some(documents::Grid {
            row: Some(scan.field("row_key")),
            column: Some(scan.field("column_key")),
            frame: Some(scan.field("timestamp")),
            rows: vec![entry("sensor", "Sensor")],
            columns: vec![entry("site", "Site")],
            ..Default::default()
        }),
        ..Default::default()
    };
    let map = documents::Section {
        cards: vec![surface.into(), grid.into()],
        ..documents::Section::new("Map")
    };
    let document = model::Document::from(documents::Document {
        sections: vec![map],
        ..documents::Document::new("Scan")
    });
    assert!(
        document.sections[0].cards[1]
            .body
            .as_ref()
            .is_some_and(|body| matches!(body, card::Body::Plot(plot) if plot.grid.as_ref().unwrap().frame.is_some()))
    );
    assert_eq!(model::Document::decode(document.encode_to_vec().as_slice()).unwrap(), document);
    let categories = || documents::Bar {
        x: Some(scan.field("category")),
        y: vec![documents::Trace::from(scan.field("value"))],
        ..Default::default()
    };
    let grouped = documents::Bar {
        series_by: Some(scan.field("group")),
        arrangement: Some(BarArrangement::Grouped),
        ..categories()
    };
    let stacked = documents::Bar {
        arrangement: Some(BarArrangement::Stacked),
        ..grouped.clone()
    };
    let pareto = documents::Bar { pareto: true, ..categories() };
    let pie = documents::Pie {
        x: Some(scan.field("category")),
        y: vec![documents::Trace::from(scan.field("value"))],
        hole: Some(0.5),
        ..Default::default()
    };
    let sigma = documents::Xy {
        x: Some(scan.field("position")),
        y: vec![documents::Trace::from(scan.field("value"))],
        interval: Some(XyInterval::Sigma),
        ..Default::default()
    };
    assert_eq!(model::Plot::from(grouped).arrangement, Some(BarArrangement::Grouped as i32));
    assert_eq!(model::Plot::from(stacked).arrangement, Some(BarArrangement::Stacked as i32));
    assert!(model::Plot::from(pareto).pareto);
    assert_eq!(model::Plot::from(pie).hole, Some(0.5));
    assert_eq!(model::Plot::from(sigma).interval, Some(XyInterval::Sigma as i32));
    let stable = documents::Contour {
        id: "stable".into(),
        y: vec![documents::Trace {
            z: Some(scan.field("temperature") * 2.0),
            ..Default::default()
        }],
        columns: Some(6),
        ..Default::default()
    };
    let card = model::Card::from(stable);
    let metadata = card.metadata.as_ref().unwrap();
    assert_eq!((metadata.identifier.as_str(), metadata.label.as_str()), ("stable", "temperature"));
    assert_eq!(card.layout.unwrap().columns, 6);
}

#[test]
fn composed_layouts_nest_cards_with_their_spans() {
    let scan = FieldReference::new("scan");
    let voltage = documents::TimeSeries {
        label: "Voltage".into(),
        y: vec![scan.field("voltage").into()],
        rows: Some(2),
        ..Default::default()
    };
    let notes = documents::Text {
        label: "Notes".into(),
        markdown: "Steady.".into(),
        ..Default::default()
    };
    let side = documents::Layout {
        cards: vec![notes.into(), documents::Records::default().into()],
        ..Default::default()
    };
    let supply = documents::Layout {
        widths: vec![2, 1],
        cards: vec![voltage.into(), side.into()],
        columns: Some(8),
        ..Default::default()
    };
    let section = model::Section::from(documents::Section {
        cards: vec![supply.into()],
        ..documents::Section::new("Supply")
    });
    let [card] = section.cards.as_slice() else { panic!("one layout card") };
    let Some(card::Body::Arrangement(layout)) = card.body.as_ref() else { panic!("layout body") };
    assert_eq!(layout.widths, vec![2, 1]);
    assert_eq!(card.layout.unwrap().columns, 8);
    assert_eq!(layout.cards[0].layout.unwrap().rows, 2);
    assert!(layout.cards[1].layout.is_none());
    assert_eq!(layout.cards[1].arranged().len(), 2);
    assert_eq!(section.leaf_cards().count(), 3);
    let document = model::Document {
        sections: vec![section],
        ..Default::default()
    };
    assert_eq!(document.validate(), Ok(()));
    let mut wide = document.clone();
    let Some(card::Body::Arrangement(layout)) = wide.sections[0].cards[0].body.as_mut() else { unreachable!() };
    layout.cards[0].layout.as_mut().unwrap().columns = 3;
    assert!(wide.validate().unwrap_err().contains("At Most Its 2 Columns"));
}

#[test]
fn product_wrappers_reuse_library_payloads_with_client_admission() {
    let pool = dokime_protocol::descriptor_pool();
    let wrappers = [
        ("access", "Listener"),
        ("access", "Pairings"),
        ("access", "Certificates"),
        ("status", "Logs"),
        ("status", "TraceEvents"),
        ("status", "Diagnostics"),
        ("", "Operations"),
        ("", "Invocations"),
    ];
    for (resource, name) in wrappers {
        let suffix = if resource.is_empty() { String::new() } else { format!(".{resource}") };
        let package = format!("dokime.host.v1{suffix}");
        let service = pool.get_service_by_name(&format!("{package}.{name}")).unwrap();
        assert_eq!(service.parent_file().services().count(), 1);
        assert_eq!(service.parent_file().name().rsplit('/').next().unwrap(), format!("{}.proto", AsSnakeCase(name)));
        for method in service.methods() {
            assert_eq!(method_callers(&method).unwrap(), Callers::Clients);
            let payload_package = format!("harmos.host.v1{suffix}");
            assert_eq!(method.input().full_name(), format!("{payload_package}.{name}{}Request", method.name()));
            assert_eq!(method.output().full_name(), format!("{payload_package}.{name}{}Response", method.name()));
            assert!(!method.is_client_streaming());
            assert_eq!(method.is_server_streaming(), method.name() == "Watch");
            let request = DynamicMessage::new(method.input());
            let encoded = request.encode_to_vec();
            assert_eq!(DynamicMessage::decode(method.input(), encoded.as_slice()).unwrap(), request);
        }
    }
    assert!(pool.services().all(|service| !service.package_name().starts_with("harmos.host.v1")));
    for name in ["Time", "Schemas", "Streams"] {
        assert!(pool.get_service_by_name(&format!("dokime.host.v1.{name}")).is_none());
    }
    for service in pool.services().filter(|service| service.package_name() == "dokime.plugin.v1") {
        for method in service.methods() {
            assert!(method_callers(&method).is_err());
        }
    }
}

#[test]
fn product_plugin_policy_owns_administration_payloads_and_preserves_origin() {
    // Resolve Product Policy on Library Payloads: Only Creation Carries Product Provenance.
    let pool = dokime_protocol::descriptor_pool();
    for (package, name) in [("dokime.host.v1", "Plugins"), ("dokime.host.v1.plugins", "Settings")] {
        let service = pool.get_service_by_name(&format!("{package}.{name}")).unwrap();
        let library = package.replacen("dokime", "harmos", 1);
        for method in service.methods() {
            assert_eq!(method_callers(&method).unwrap(), Callers::Clients);
            let input = if method.name() == "Create" { package } else { &library };
            assert_eq!(method.input().full_name(), format!("{input}.{name}{}Request", method.name()));
            assert_eq!(method.output().full_name(), format!("{library}.{name}{}Response", method.name()));
            assert!(!method.is_client_streaming());
            assert_eq!(method.is_server_streaming(), method.name() == "Watch");
        }
    }

    // Preserve Optional Creation Provenance and SDK Compatibility Through Typed and Reflected Decoding.
    let request = PluginsCreateRequest {
        name: "sample".into(),
        placement: Some(PluginPlacement {
            kind: Some(plugin_placement::Kind::Remote(PluginRemote { url: "http://127.0.0.1:7001".into() })),
        }),
        value: Some(PluginValue { enabled: true }),
        origin: Some("sample-registration".into()),
        sdk_version: Some(env!("CARGO_PKG_VERSION").into()),
        bundle: None,
    };
    let method = pool.get_service_by_name("dokime.host.v1.Plugins").unwrap().methods().find(|method| method.name() == "Create").unwrap();
    assert_eq!(method.input(), request.descriptor());
    let reflected = DynamicMessage::decode(method.input(), request.encode_to_vec().as_slice()).unwrap();
    assert_eq!(reflected.transcode_to::<PluginsCreateRequest>().unwrap(), request);
    let absent = PluginsCreateRequest {
        origin: None,
        sdk_version: None,
        ..request
    };
    let decoded = PluginsCreateRequest::decode(absent.encode_to_vec().as_slice()).unwrap();
    assert_eq!(decoded.origin, None);
    assert_eq!(decoded.sdk_version, None);
}

#[test]
fn reflected_case_creation_preserves_frozen_origin_and_outcome() {
    // Reflect Plan Admission Against the Final Resource Service.
    let request = CasesCreateRequest {
        plan: Some(SelectionPlan {
            selections: vec![RegisteredSelection {
                suite_id: "measurement".into(),
                template_id: "measurement.sample".into(),
                parameters: vec![RegisteredSelectionParametersEntry {
                    key: "limits".into(),
                    value: Some(SelectionValues {
                        values: vec![Value {
                            kind: Some(value::Kind::Integer(i64::MAX)),
                        }],
                    }),
                }],
                ..Default::default()
            }],
            ..Default::default()
        }),
        request_id: "plan-request".into(),
        ..Default::default()
    };
    let service = dokime_protocol::descriptor_pool().get_service_by_name("dokime.host.v1.Cases").unwrap();
    let method = service.methods().find(|method| method.name() == "Create").unwrap();
    assert_eq!(method.input(), request.descriptor());
    let reflected = DynamicMessage::decode(method.input(), request.encode_to_vec().as_slice()).unwrap();
    assert_eq!(reflected.transcode_to::<CasesCreateRequest>().unwrap(), request);

    // Round-Trip a Frozen Case Through the Final Response Wrapper.
    let origin = Origin {
        kind: Some(origin::Kind::PluginRun(PluginRun {
            plugin: "measurement".into(),
            template: "measurement.sample".into(),
            digest: vec![42; 32],
            test_case: Some(TestCase {
                streams: vec!["measurement.samples".into()],
                ..Default::default()
            }),
            started_at: Some(Timestamp { seconds: 1_700_000_000, nanos: 17 }),
        })),
    };
    let planned = CasesCreateResponse {
        cases: vec![PlannedCase {
            case_id: "case".into(),
            origin: Some(origin.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let planned = CasesCreateResponse::decode(planned.encode_to_vec().as_slice()).unwrap();
    let response = ExecutionsGetResponse {
        execution: Some(ExecutionDetail {
            origin: planned.cases[0].origin.clone(),
            outcome: Some(ExecutionOutcome {
                attribution: Some(execution_outcome::Attribution::Evaluated(EvaluatedOutcome {
                    status: ResultStatus::Passed as i32,
                    reason: "criterion".into(),
                })),
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let service = dokime_protocol::descriptor_pool().get_service_by_name("dokime.host.v1.Executions").unwrap();
    let method = service.methods().find(|method| method.name() == "Get").unwrap();
    let reflected = DynamicMessage::decode(method.output(), response.encode_to_vec().as_slice()).unwrap();
    let decoded = reflected.transcode_to::<ExecutionsGetResponse>().unwrap();
    assert_eq!(decoded, response);
    assert_eq!(decoded.execution.unwrap().origin, Some(origin));
}

#[test]
fn lifecycle_bindings_share_payloads_without_sharing_identity_or_policy() {
    // Independent Dotted Bindings Share One Typed Step Payload Family.
    let mut catalog = Declarations::default();
    for (id, seconds) in [("measurement.sample.step.0", 2), ("measurement.sample.step.1", 9)] {
        catalog.operations.push(OperationContract {
            id: id.into(),
            request: StepsExecuteRequest::default().descriptor().full_name().into(),
            response: StepsExecuteResponse::default().descriptor().full_name().into(),
            visibility: Visibility::Protected as i32,
            policy: Some(OperationPolicy {
                timeout: Some(Duration { seconds, nanos: 0 }),
                ..Default::default()
            }),
            ..Default::default()
        });
    }
    let case = TestCase {
        steps: catalog
            .operations
            .iter()
            .map(|operation| Step {
                operation: operation.id.clone(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let restored = Declarations::decode(catalog.encode_to_vec().as_slice()).unwrap();
    assert_eq!(restored, catalog);
    assert_ne!(restored.operations[0].id, restored.operations[1].id);
    assert_ne!(restored.operations[0].policy, restored.operations[1].policy);
    assert_eq!(restored.operations[0].request, restored.operations[1].request);
    assert_eq!(case.steps[1].operation, restored.operations[1].id);
}

#[test]
fn contour_options_reject_unknown_renders_and_trajectory_z() {
    let mut request = dokime_protocol::host::plots::PlotRequest {
        plot_type: PlotKind::Contour as i32,
        z_field: Some("value".into()),
        ..Default::default()
    };
    for render in [3, 4] {
        request.render = render;
        assert!(request.validate_plot_options().unwrap_err().contains("Cells or Bands"));
    }
    request.render = ContourRender::Cells as i32;
    assert!(request.validate_plot_options().is_ok());
    request.plot_type = PlotKind::Trajectory as i32;
    assert!(request.validate_plot_options().is_err());
}

#[test]
fn heat_strip_builder_roundtrips_and_request_shape_refuses_invalid_options() {
    let source = FieldReference::new("scan");
    for reduction in [Reduction::Last, Reduction::Max, Reduction::Mean, Reduction::Count] {
        let model = model::Plot::from(documents::HeatStrip {
            y: vec![documents::Trace::from(source.field("value"))],
            cells: Some(source.field("cell")),
            facet: Some(source.field("facet")),
            reduction: Some(reduction),
            ..Default::default()
        });
        assert_eq!(dokime_protocol::model::Plot::decode(model.encode_to_vec().as_slice()).unwrap(), model);
        let mut request = dokime_protocol::host::plots::PlotRequest {
            plot_type: model.kind,
            y_expressions: model.traces.into_iter().filter_map(|trace| trace.y).collect(),
            cell_expression: model.cell,
            facet_expression: model.facet,
            reduction: model.reduction,
            ..Default::default()
        };
        assert!(request.validate_plot_options().is_ok());
        request.reduction = None;
        assert!(request.validate_plot_options().is_ok());
        request.reduction = Some(Reduction::Min as i32);
        assert!(request.validate_plot_options().is_err());
        request.reduction = Some(reduction as i32);
        request.cell_expression = None;
        assert!(request.validate_plot_options().is_err());
    }
    assert_eq!(model::Plot::from(documents::HeatStrip::default()).reduction, Some(Reduction::Last as i32));
}
