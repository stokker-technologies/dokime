// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Document, Session, Source};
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
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
        crate::client::init(cx);
        crate::route::install(cx);
    });
    let root = tempfile::tempdir().unwrap();
    let connection = ConnectionSession::default();
    let desktop = DesktopSession::attached(connection.clone());
    let inbox = cx.new(|_| Inbox::load(root.path().join("notifications.json")));
    let session = cx.new(|cx| Session::new(desktop, connection, inbox, cx));
    let mut document = None;
    let window = cx.open_window(size(px(width), px(840.)), |window, cx| {
        let view = cx.new(|cx| Document::new(session, Source { execution }, window, cx));
        document = Some(view.clone());
        Root::new(view, window, cx)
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
    until(cx, &|w, _| w.try_find("Report").is_some());
    act(window, cx, |w, cx| {
        let data = doc.read(cx).capture.read(cx).value.as_ref().unwrap();
        let rows = dokime_presentation::cycle::step_rows(data.steps.as_ref().unwrap(), None);
        assert!(rows.iter().all(|r| texts(w).iter().any(|t| t == r.label)));
        assert!(data.notes.as_ref().unwrap().notes.iter().all(|n| texts(w).contains(&n.message)));
        assert!(w.find("Steps & Criteria").bounds().top() < w.find("Report").bounds().top());
        assert!(w.find("Report").bounds().top() < w.find("Records").bounds().top());
        if !data.trace.as_ref().unwrap().snapshots.is_empty() {
            assert!(w.find("Traceability").bounds().top() > w.find("Records").bounds().top());
        }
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
            let id = d.source.execution.clone();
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
        let before = w.find("Report").bounds().size.height;
        w.click("root/0", cx);
        assert!(w.find("Report").bounds().size.height < before);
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
            assert!(w.find("record-fields").visible());
            w.press("escape", cx);
        });
    }
}

#[gpui_kit::test]
fn live_records(cx: &mut TestAppContext) {
    let (window, doc) = open(cx, String::new(), 420.);
    let timeline = doc.read_with(cx, |doc, _| doc.timeline.clone());
    act(window, cx, |w, cx| {
        w.replace_root(cx, |w, cx| Root::new(timeline.clone(), w, cx));
    });
    let shows = |w: &Window, text: &str| gpui_kit::base::test_support::texts(w).iter().any(|s| s.visible() && s.text() == text);
    act(window, cx, |w, _| assert!(shows(w, "No Records")));
    timeline.update(cx, |t, cx| t.sample_status(true, None, cx));
    act(window, cx, |w, _| assert!(shows(w, "Loading Records")));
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
        assert!(shows(w, "2000 of 2022 Records"));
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
