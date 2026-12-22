// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Document, Section, Session, api};
use crate::{
    connection::ConnectionSession,
    native_session::{BackendSelection, DesktopSession, launch},
    notifications::Inbox,
};
use gpui_kit::{
    App, AppContext, Entity, ScrollDelta, TestAppContext, Window, WindowHandle, base::Root, point, px, size, test::TestWindowExt,
};
use std::time::{Duration, Instant};

pub(crate) fn open(cx: &mut TestAppContext, execution: String, width: f32) -> (WindowHandle<Root>, Entity<Document>) {
    let scope = api::DocumentScope {
        execution_id: execution,
        ..Default::default()
    };
    scoped(cx, scope, width)
}

fn scoped(cx: &mut TestAppContext, scope: api::DocumentScope, width: f32) -> (WindowHandle<Root>, Entity<Document>) {
    use gpui_kit::{InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, component::v_flex, test::TestSupportExt};
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
        crate::client::init(cx);
        crate::route::install(None, cx);
    });
    let root = tempfile::tempdir().unwrap();
    let connection = ConnectionSession::default();
    let desktop = DesktopSession::attached(connection.clone());
    let inbox = cx.new(|_| Inbox::load(root.path().join("notifications.json")));
    let session = cx.new(|cx| Session::new(desktop, connection, inbox, cx));
    let mut document = None;
    let window = cx.open_window(size(px(width), px(840.)), |window, cx| {
        let view = cx.new(|cx| Document::new(session, scope, window, cx));
        document = Some(view.clone());
        struct Page(Entity<Document>);
        impl gpui_kit::Render for Page {
            fn render(&mut self, _: &mut Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
                v_flex().id("document").size_full().overflow_y_scroll().p_4().child(self.0.clone()).test_support()
            }
        }
        Root::new(cx.new(|_| Page(view)), window, cx)
    });
    (window, document.unwrap())
}

pub(crate) fn act(window: WindowHandle<Root>, cx: &mut TestAppContext, action: impl FnOnce(&mut Window, &mut App)) {
    cx.update_window(window.into(), |_, w, cx| {
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        action(w, cx);
    })
    .unwrap();
    cx.run_until_parked();
}

#[gpui_kit::test]
fn disconnected_document_and_read_failure(cx: &mut TestAppContext) {
    let (window, doc) = open(cx, String::new(), 420.);
    act(window, cx, |w, _| assert_eq!(w.find("document-notice").label(), Some("Loading Document")));
    doc.update(cx, |doc, cx| {
        doc.capture.update(cx, |state, cx| {
            state.error = Some(tonic::Status::not_found("Missing Execution"));
            cx.notify();
        })
    });
    act(window, cx, |w, _| assert_eq!(w.find("document-notice").label(), Some("Document Unavailable")));
}

fn page(
    cards: Vec<(&str, super::Body, super::Binding, dokime_sdk::EvidenceScope)>, values: Vec<api::document_frame_frame::Kind>,
) -> api::DocumentsWatchResponse {
    use api::{document_frame_frame::Kind as Frame, document_layout_node_node::Kind as Layout};
    let mut frames = vec![Frame::Header(api::DocumentHeader {
        document_id: "report".into(),
        metadata: Some(Default::default()),
        ..Default::default()
    })];
    let count = cards.len() as u64;
    let partial = cards.iter().any(|(_, _, result, _)| matches!(result, super::Binding::Pending(_)));
    for (i, (name, body, result, scope)) in cards.into_iter().enumerate() {
        let metadata = Some(dokime_sdk::Metadata::new(name, name));
        frames.extend([
            Frame::Card(api::DocumentCard {
                metadata: metadata.clone(),
                scope: Some(scope),
                body: Some(api::DocumentCardBody { kind: Some(body) }),
                ..Default::default()
            }),
            Frame::Binding(api::DocumentBinding {
                metadata,
                source_id: name.into(),
                result: Some(api::DocumentBindingResult { kind: Some(result) }),
            }),
            Frame::LayoutNode(api::DocumentLayoutNode {
                ordinal: i as u64,
                node: Some(api::DocumentLayoutNodeNode {
                    kind: Some(Layout::Placement(api::DocumentPlacement {
                        card_id: name.into(),
                        ..Default::default()
                    })),
                }),
                ..Default::default()
            }),
        ]);
    }
    let counts = api::DocumentCompletion {
        partial,
        card_count: count,
        binding_count: count,
        layout_node_count: count,
        ..Default::default()
    };
    frames.push(Frame::StructureComplete(api::DocumentCompletion {
        frame_count: frames.len() as u64 + 1,
        ..counts
    }));
    frames.push(Frame::EvidenceCut(Default::default()));
    frames.extend(values);
    frames.push(Frame::Completion(api::DocumentCompletion {
        frame_count: frames.len() as u64 + 1,
        ..counts
    }));
    api::DocumentsWatchResponse {
        frames: frames
            .into_iter()
            .map(|kind| api::DocumentFrame {
                frame: Some(api::DocumentFrameFrame { kind: Some(kind) }),
            })
            .collect(),
        ..Default::default()
    }
}

fn owner(kind: api::DocumentCardKind) -> super::Body {
    super::Body::Owner(api::DocumentOwnerReference { kind: kind as i32, ..Default::default() })
}

#[gpui_kit::test]
fn case_document_preserves_run_labels_and_summary_rows(cx: &mut TestAppContext) {
    use super::{Binding, Body};
    use api::document_frame_frame::Kind as Frame;
    use dokime_presentation::plots;
    use dokime_sdk::{Metadata, Value, value};
    let scope = api::DocumentScope {
        cycle_id: "cycle".into(),
        case_id: "case".into(),
        ..Default::default()
    };
    let (window, doc) = scoped(cx, scope.clone(), 1200.);
    cx.simulate_window_resize(window.into(), size(px(1200.), px(1440.)));
    let runs = ["Before #1", "After #3"];
    let mut values = vec![];
    for (i, label) in runs.iter().enumerate() {
        values.push(Frame::SummaryGroup(api::DocumentSummaryGroup {
            card_id: "Results".into(),
            ordinal: i as u64,
            metadata: Some(Metadata::new(format!("run-{i}"), *label)),
            tile_count: 1,
        }));
        values.push(Frame::SummaryTile(api::DocumentSummaryTile {
            card_id: "Results".into(),
            group_ordinal: i as u64,
            metadata: Some(Metadata::new("reading", "Reading")),
            value: Some(Value {
                kind: Some(value::Kind::UnsignedInteger([11, 31][i])),
            }),
            ..Default::default()
        }));
    }
    let mut def = api::DocumentPlotDefinition::default();
    let request = def.request.get_or_insert_default();
    request.plot_id = Some("signal".into());
    request.plot_type = dokime_sdk::PlotKind::TimeSeries as i32;
    request.series_by = Some("Run".into());
    let column = api::PlotColumn {
        y: [1., 2.].map(|v| api::NullableNumber { value: Some(v) }).into(),
        ..Default::default()
    };
    let envelope = api::PlotEnvelope {
        payload: Some(api::PlotPayload {
            series_by: request.series_by.clone(),
            series: runs
                .map(|run| api::PlotSeries {
                    key: format!("signal/{run}"),
                    label: format!("Signal · {run}"),
                    ..Default::default()
                })
                .into(),
            frame: Some(api::PlotFrame {
                mode: Some(api::PlotCartesianMode::Aligned as i32),
                time: vec![0., 1.],
                series: vec![column.clone(), column],
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    };
    let plot =
        plots::project(&plots::descriptor(&def).unwrap(), &envelope, None, None, &dokime_plots::Theme::light(), |_, _| None).unwrap();
    let page = page(
        vec![
            ("Results", Body::Summary(Default::default()), Binding::Summary(api::DocumentSummary { group_count: 2 }), Default::default()),
            ("Signal", owner(api::DocumentCardKind::Plot), Binding::Plot(def), Default::default()),
        ],
        values,
    );
    doc.update(cx, |d, cx| {
        d.capture.update(cx, |c, _| c.value = Some(super::Capture { scope, ..Default::default() }.into()));
        d.receive(page, cx);
        d.panels.sample("signal", plot, cx);
        cx.notify();
    });
    // Layout, background plot preparation, then the legend from the prepared scene.
    for _ in 0..3 {
        act(window, cx, |_, _| {});
    }
    act(window, cx, |w, _| {
        assert!(w.find("Case Document").visible());
        let texts = gpui_kit::base::test_support::texts(w);
        let labels = texts.iter().filter(|t| t.visible()).map(|t| t.text()).collect::<Vec<_>>();
        for label in ["Before #1", "11", "After #3", "31", "Signal · Before #1", "Signal · After #3"] {
            assert!(labels.contains(&label), "{label} missing from {labels:?}");
        }
    });
}

#[gpui_kit::test]
fn cycle_evidence_uses_each_owner_scope_after_completion(cx: &mut TestAppContext) {
    use api::DocumentCardKind::*;
    use dokime_sdk::EvidenceScope;
    let scope = api::DocumentScope {
        cycle_id: "cycle".into(),
        ..Default::default()
    };
    let (window, doc) = scoped(cx, scope.clone(), 1200.);
    let records = EvidenceScope {
        cycle_id: Some("cycle".into()),
        template_id: Some("sample".into()),
        ..Default::default()
    };
    let files = EvidenceScope {
        cycle_id: Some("cycle".into()),
        case_id: Some("case".into()),
        ..Default::default()
    };
    let trace = EvidenceScope {
        execution_id: Some("run".into()),
        ..Default::default()
    };
    let cards =
        [("Records", Records, &records), ("Media", Media, &files), ("Artifacts", Artifacts, &files), ("Trace", Traceability, &trace)];
    let mut page = page(
        cards.into_iter().map(|(label, kind, scope)| (label, owner(kind), super::Binding::Literal(true), scope.clone())).collect(),
        vec![],
    );
    let completion = api::DocumentsWatchResponse {
        frames: vec![page.frames.pop().unwrap()],
        ..Default::default()
    };
    doc.update(cx, |d, cx| {
        d.capture.update(cx, |c, _| c.value = Some(super::Capture { scope, ..Default::default() }.into()));
        d.receive(page, cx);
        assert!(d.sections.is_empty());
    });
    act(window, cx, |w, _| assert_eq!(w.find("document-notice").label(), Some("Loading Document")));
    doc.update(cx, |d, cx| {
        d.receive(completion, cx);
        let scopes: Vec<_> = d.sections.iter().map(|(owner, _)| (owner.kind, owner.scope.clone())).collect();
        assert_eq!(scopes, [(Records, records), (Artifacts, files), (Traceability, trace)]);
        cx.notify();
    });
    act(window, cx, |w, _| {
        for id in ["Cycle Document", "evidence-Records", "evidence-Media", "evidence-Trace"] {
            assert_eq!(w.find_all(id).len(), 1);
        }
    });
}

#[gpui_kit::test]
fn failed_and_pending_evidence_stay_in_the_report(cx: &mut TestAppContext) {
    use super::Binding;
    use api::DocumentCardKind::*;
    let scope = api::DocumentScope {
        cycle_id: "cycle".into(),
        case_id: "case".into(),
        ..Default::default()
    };
    let (window, doc) = scoped(cx, scope.clone(), 1200.);
    let evidence = dokime_sdk::EvidenceScope {
        cycle_id: Some("cycle".into()),
        case_id: Some("case".into()),
        ..Default::default()
    };
    let failure = Binding::Failure(api::DocumentCardFailure {
        message: "Clear unsupported filters.".into(),
        ..Default::default()
    });
    let update = page(
        vec![
            ("Filtered records", owner(Records), failure, evidence.clone()),
            ("Run files", owner(Media), Binding::Pending(true), evidence),
        ],
        vec![],
    );
    doc.update(cx, |d, cx| {
        d.capture.update(cx, |c, _| c.value = Some(super::Capture { scope, ..Default::default() }.into()));
        d.receive(update, cx);
        assert!(d.sections.is_empty());
    });
    act(window, cx, |w, _| {
        let texts = gpui_kit::base::test_support::texts(w);
        for label in ["Filtered records", "Clear unsupported filters.", "Run files", "Waiting for Data"] {
            assert!(texts.iter().any(|t| t.visible() && t.text() == label), "Missing {label}");
        }
    });
}

#[gpui_kit::test]
fn adding_a_template_keeps_the_existing_records_view(cx: &mut TestAppContext) {
    use api::DocumentCardKind::Records;
    let scope = api::DocumentScope {
        cycle_id: "cycle".into(),
        ..Default::default()
    };
    let (window, doc) = scoped(cx, scope.clone(), 1200.);
    let records = |template: Option<&str>| {
        let scope = dokime_sdk::EvidenceScope {
            cycle_id: Some("cycle".into()),
            template_id: template.map(str::to_owned),
            ..Default::default()
        };
        let label = if template.is_some() { "Sample records" } else { "All records" };
        (label, owner(Records), super::Binding::Literal(true), scope)
    };
    doc.update(cx, |d, cx| {
        d.capture.update(cx, |c, _| c.value = Some(super::Capture { scope, live: true, ..Default::default() }.into()));
        d.receive(page(vec![records(None)], vec![]), cx);
        let Section::Records(original) = d.sections[0].1.clone() else { panic!() };
        d.receive(page(vec![records(Some("sample")), records(None)], vec![]), cx);
        assert!(matches!(&d.sections[0].1, Section::Records(new) if new != &original));
        assert!(matches!(&d.sections[1].1, Section::Records(kept) if kept == &original));
    });
    act(window, cx, |w, _| {
        assert_eq!(w.find("evidence-Sample records").label(), Some("Sample records"));
        assert_eq!(w.find("evidence-All records").label(), Some("All records"));
    });
    let mut update = page(vec![records(Some("sample")), records(None)], vec![]);
    for frame in &mut update.frames {
        if let Some(api::document_frame_frame::Kind::Binding(binding)) = frame.frame.as_mut().and_then(|f| f.kind.as_mut()) {
            binding.metadata.as_mut().unwrap().label = "Readings".into();
        }
    }
    doc.update(cx, |d, cx| d.receive(update, cx));
    act(window, cx, |w, _| {
        assert_eq!(w.find("evidence-Sample records").label(), Some("Readings"));
        assert_eq!(w.find("evidence-All records").label(), Some("Readings"));
    });
}

#[gpui_kit::test]
#[ignore = "Requires an execution on a disposable local host"]
fn execution_document(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let id = std::env::var("DOCUMENT_EXECUTION").unwrap();
    let request = launch::parse(["--endpoint".into(), std::env::var("DOCUMENT_ENDPOINT").unwrap()]).unwrap().unwrap();
    let (window, doc) = open(cx, id, std::env::var("DOCUMENT_WIDTH").map_or(1200., |s| s.parse().unwrap()));
    doc.update(cx, |doc, cx| {
        let desktop = doc.session.read(cx).desktop.clone();
        crate::client::unary(cx, async move { desktop.select(BackendSelection::Attach { request }).await }, |_, result, _| {
            result.unwrap();
        })
        .detach();
    });
    let start = Instant::now();
    loop {
        act(window, cx, |_, _| {});
        if doc.read_with(cx, |d, cx| {
            assert!(d.capture.read(cx).error.is_none(), "{:?}", d.capture.read(cx).error);
            assert!(d.error.is_none(), "{:?}", d.error);
            !d.pages.is_empty()
        }) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "No document");
        std::thread::yield_now();
    }
    let texts = |w: &Window| {
        gpui_kit::base::test_support::texts(w).into_iter().filter(|s| s.visible()).map(|s| s.text().to_owned()).collect::<Vec<_>>()
    };
    let until = |cx: &mut TestAppContext, ready: &dyn Fn(&Window, &App) -> bool| {
        let mut ok = false;
        while !ok {
            act(window, cx, |w, cx| ok = ready(w, cx));
            assert!(start.elapsed() < Duration::from_secs(60), "Document did not settle");
            std::thread::yield_now();
        }
    };
    until(cx, &|w, _| w.try_find("Execution Document").is_some());
    until(cx, &|_, cx| {
        doc.read(cx).sections.iter().any(|(_, s)| matches!(s, Section::Traceability(trace) if trace.read(cx).value.is_some()))
    });
    act(window, cx, |w, _| {
        assert!(w.find("Execution Document").bounds().top() < w.find("Records").bounds().top());
        assert!(w.find("Traceability").bounds().top() > w.find("Records").bounds().top());
    });
    if let Ok(word) = std::env::var("DOCUMENT_FIND") {
        until(cx, &|w, _| w.try_find("open").is_some_and(|s| s.visible()));
        act(window, cx, |w, cx| w.click("open", cx));
        until(cx, &|w, _| w.try_find("find-text").is_some());
        act(window, cx, |w, cx| {
            w.click("find-text", cx);
            w.input(&word, cx);
            assert_eq!(w.find("find-text").value(), Some(word.as_str()));
        });
        until(cx, &|w, _| texts(w).iter().any(|s| s.starts_with("Line ")) || texts(w).iter().any(|s| s.contains(&word)));
        act(window, cx, |w, cx| w.click("find", cx));
        until(cx, &|w, _| texts(w).iter().any(|s| s.starts_with("Line ")));
        act(window, cx, |w, cx| {
            w.click("follow", cx);
            w.press("escape", cx);
        });
    }
    if let Ok(filename) = std::env::var("DOCUMENT_MEDIA") {
        until(cx, &|w, _| texts(w).contains(&filename));
        act(window, cx, |w, cx| w.click("Media", cx));
        until(cx, &|w, _| texts(w).contains(&"Image Preview".into()));
        act(window, cx, |w, cx| w.click("open", cx));
        until(cx, &|w, _| texts(w).iter().filter(|s| *s == "Image Preview").count() == 2);
        act(window, cx, |w, cx| w.press("escape", cx));
        act(window, cx, |w, cx| w.click("download", cx));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved.png");
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        until(cx, &|w, _| texts(w).contains(&"Download Complete".into()));
        let (tx, rx) = std::sync::mpsc::channel();
        doc.update(cx, |d, cx| {
            let host = d.session.read(cx).client.clone().unwrap();
            let id = d.capture.read(cx).value.as_ref().unwrap().scope.execution_id.clone();
            crate::client::unary(
                cx,
                async move {
                    host.client()
                        .content
                        .artifacts
                        .list(dokime_sdk::ArtifactScope {
                            execution_id: Some(id),
                            ..Default::default()
                        })
                        .await
                },
                move |_, r, _| tx.send(r).unwrap(),
            )
            .detach();
        });
        let files = loop {
            act(window, cx, |_, _| {});
            if let Ok(r) = rx.try_recv() {
                break r.unwrap().artifacts;
            }
            assert!(start.elapsed() < Duration::from_secs(60));
        };
        let metadata = files.iter().find(|f| f.filename == filename).unwrap();
        use sha2::{Digest, Sha256};
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(bytes.len() as u64, metadata.size_bytes);
        let digest = Sha256::digest(&bytes);
        for (i, byte) in digest.iter().enumerate() {
            assert_eq!(format!("{byte:02x}"), metadata.sha256[i * 2..i * 2 + 2]);
        }
        act(window, cx, |w, cx| w.click("Files", cx));
    }
    let scroll = |cx: &mut TestAppContext| act(window, cx, |w, cx| w.scroll("document", ScrollDelta::Pixels(point(px(0.), px(-450.))), cx));
    for _ in 0..4 {
        if cx
            .update_window(window.into(), |_, w, _| {
                w.find("root/0").visible() && w.find("root/0").bounds().bottom() < w.viewport_size().height
            })
            .unwrap()
        {
            break;
        }
        scroll(cx);
    }
    act(window, cx, |w, cx| {
        let before = w.find("Execution Document").bounds().size.height;
        w.click("root/0", cx);
        assert!(w.find("Execution Document").bounds().size.height > before);
        w.click("root/0", cx);
        assert_eq!(w.find("Execution Document").bounds().size.height, before);
        w.click("root/0", cx);
    });
    scroll(cx);
    until(cx, &|_, cx| doc.read(cx).panels.painted(cx));
    act(window, cx, |w, cx| {
        use gpui_kit::test::TestQueryExt;
        let button = w.find_all_by_label("Plot Settings").into_iter().find(|s| s.visible()).unwrap();
        w.click(button.path().last().unwrap().clone(), cx);
        w.click(("window", 5usize), cx);
    });
    // The Open Settings Cover the Document's Center, Where It Is Scrolled.
    act(window, cx, |w, cx| w.press("escape", cx));
    if std::env::var_os("DOCUMENT_RECORDS").is_some() {
        for _ in 0..14 {
            if cx.update_window(window.into(), |_, w, _| w.try_find(("record", 0usize)).is_some_and(|s| s.visible())).unwrap() {
                break;
            }
            scroll(cx);
        }
        act(window, cx, |w, cx| {
            w.click(("record", 0usize), cx);
        });
        act(window, cx, |w, cx| {
            assert!(w.find("record-details").visible());
            w.press("escape", cx);
        });
    }
}

#[gpui_kit::test]
fn live_records(cx: &mut TestAppContext) {
    open(cx, String::new(), 420.);
    let timeline = cx.new(|_| super::timeline::Timeline::default());
    let window = cx.open_window(size(px(420.), px(840.)), |w, cx| Root::new(timeline.clone(), w, cx));
    let shows = |w: &Window, text: &str| gpui_kit::base::test_support::texts(w).iter().any(|s| s.visible() && s.text() == text);
    act(window, cx, |w, _| assert!(shows(w, "No Records")));
    timeline.update(cx, |t, cx| t.sample_status(true, None, cx));
    act(window, cx, |w, _| assert!(shows(w, "Loading…")));
    timeline.update(cx, |t, cx| t.sample_status(false, Some("Records Unavailable"), cx));
    act(window, cx, |w, _| assert!(shows(w, "Records Unavailable")));
    timeline.update(cx, |t, cx| {
        t.sample_status(false, None, cx);
        t.sample(0..2020, cx)
    });
    act(window, cx, |w, cx| {
        assert!(shows(w, "Reading 2019"));
        w.click(("record", 0usize), cx);
    });
    timeline.update(cx, |t, cx| t.sample(2020..2021, cx));
    act(window, cx, |w, cx| {
        assert!(shows(w, "Yes"));
        assert!(!shows(w, "Reading 2020"));
        w.press("escape", cx);
    });
    act(window, cx, |w, cx| {
        assert!(shows(w, "Reading 2020"));
        w.scroll(("record", 4usize), ScrollDelta::Pixels(point(px(0.), px(-140.))), cx);
    });
    timeline.update(cx, |t, cx| t.sample(2021..2022, cx));
    act(window, cx, |w, cx| {
        assert!(!shows(w, "Reading 2021"));
        w.scroll(("record", 8usize), ScrollDelta::Pixels(point(px(0.), px(240.))), cx);
    });
    act(window, cx, |w, cx| {
        assert!(shows(w, "Reading 2021"));
        w.click("record-search", cx);
        w.input("connected yes", cx);
    });
    act(window, cx, |w, cx| {
        assert!(shows(w, "2022 Records"));
        w.click("record-level", cx);
    });
    let pick = |w: &mut Window, cx: &mut App, label: &str| {
        use gpui_kit::test::TestQueryExt;
        let item = w.find_by_label(label);
        w.click(item.path().last().unwrap().clone(), cx);
    };
    act(window, cx, |w, cx| pick(w, cx, "Warning"));
    act(window, cx, |w, cx| {
        assert!(shows(w, "2 of 2022 Records"));
        w.click("record-type", cx);
    });
    act(window, cx, |w, cx| pick(w, cx, "Link Status"));
    act(window, cx, |w, cx| {
        assert!(shows(w, "1 of 2022 Records"));
        assert!(shows(w, "Reading 2000"));
        w.click("record-search", cx);
        w.input("x", cx);
    });
    act(window, cx, |w, _| assert!(shows(w, "No Matching Records")));
}

#[gpui_kit::test]
fn record_details_compare_and_step(cx: &mut TestAppContext) {
    open(cx, String::new(), 900.);
    let timeline = cx.new(|_| super::timeline::Timeline::default());
    let window = cx.open_window(size(px(900.), px(840.)), |w, cx| Root::new(timeline.clone(), w, cx));
    let shows = |w: &Window, text: &str| gpui_kit::base::test_support::texts(w).iter().any(|s| s.visible() && s.text() == text);
    timeline.update(cx, |t, cx| t.sample(7..10, cx));
    act(window, cx, |w, cx| w.click(("record", 0usize), cx));
    act(window, cx, |w, cx| {
        for text in ["3 of 3", "9", "8"] {
            assert!(shows(w, text), "{text}");
        }
        w.press("down", cx);
    });
    act(window, cx, |w, cx| {
        assert!(shows(w, "2 of 3"));
        w.click("older-record", cx);
    });
    // The Oldest Record Has Nothing Before It, Neither to Compare nor to Step To.
    act(window, cx, |w, cx| {
        assert!(shows(w, "1 of 3") && shows(w, "7") && !shows(w, "8"));
        w.press("down", cx);
        w.click("copy-7", cx);
        let json = cx.read_from_clipboard().and_then(|c| c.text()).unwrap();
        assert!(json.contains("\"reading\": 7"), "{json}");
        serde_json::from_str::<serde_json::Value>(&json).unwrap();
        w.press("up", cx);
    });
    act(window, cx, |w, cx| {
        assert!(shows(w, "2 of 3"));
        w.press("escape", cx);
    });
    act(window, cx, |w, cx| {
        assert!(w.try_find("record-details").is_none());
        w.click(("record", 0usize), cx);
    });
    // Rows Held Back Behind the Dialog Arrive Once Its Close Button Is Used.
    timeline.update(cx, |t, cx| t.sample(10..11, cx));
    act(window, cx, |w, cx| w.click("close", cx));
    act(window, cx, |w, cx| {
        assert!(w.try_find("record-details").is_none());
        w.click(("record", 0usize), cx);
    });
    act(window, cx, |w, _| assert!(shows(w, "4 of 4")));
}
