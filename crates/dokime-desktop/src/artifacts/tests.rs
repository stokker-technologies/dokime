// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Arc, ArtifactMetadata, Artifacts, Listing, Picture};
use crate::testing::{act, connected, open};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{RenderImage, Task, TestAppContext, Window, px, size};

pub(super) fn shown(w: &Window, text: &str) -> bool {
    gpui_kit::base::test_support::texts(w).into_iter().any(|s| s.visible() && s.text() == text)
}

#[gpui_kit::test]
fn file_tree(cx: &mut TestAppContext) {
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let (_, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let host = session.update(cx, |s, _| s.client.take());
    let scope = dokime_sdk::EvidenceScope {
        execution_id: Some("test".into()),
        ..Default::default()
    };
    let (handle, view) = open(cx, |w, cx| Artifacts::new(session.clone(), scope, w.window_handle(), cx));
    cx.simulate_window_resize(handle.into(), size(px(800.), px(1280.)));
    cx.update(|cx| cx.set_global(crate::settings_page::file::Density::Touch));
    let files = view.read_with(cx, |v, _| v.files.clone());
    act(handle, cx, |w, _| assert!(shown(w, "Loading…")));
    files.update(cx, |f, cx| {
        f.error = Some(tonic::Status::unavailable("Offline"));
        cx.notify()
    });
    act(handle, cx, |w, _| assert!(shown(w, "Offline")));
    let load = |names: &[&str], cx: &mut TestAppContext| {
        files.update(cx, |f, cx| {
            f.error = None;
            f.value = Some(Arc::new(Listing {
                writable: true,
                files: names
                    .iter()
                    .map(|&name| ArtifactMetadata {
                        artifact_id: name.into(),
                        filename: name.into(),
                        ..Default::default()
                    })
                    .collect(),
            }));
            cx.notify()
        })
    };
    load(&[], cx);
    act(handle, cx, |w, cx| {
        assert!(shown(w, "No Files"));
        w.click("Media", cx)
    });
    act(handle, cx, |w, cx| {
        assert!(shown(w, "No Media"));
        w.click("Files", cx)
    });
    load(&["logs/10.log", "logs/2.log"], cx);
    act(handle, cx, |w, cx| {
        assert!(w.find("logs/2.log").bounds().top() < w.find("logs/10.log").bounds().top());
        assert!(w.find("upload").bounds().size.height >= px(48.));
        w.click("/logs", cx)
    });
    load(&["logs/2.log", "logs/3.log"], cx);
    act(handle, cx, |w, cx| {
        assert!(!shown(w, "3.log"));
        w.press("right", cx)
    });
    session.update(cx, |s, _| s.client = host);
    act(handle, cx, |w, cx| {
        assert!(shown(w, "3.log"));
        w.press("down", cx);
        w.press("enter", cx)
    });
    act(handle, cx, |w, cx| {
        assert!(w.find("find-text").visible());
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        w.press("ctrl-f", cx);
        w.input("query", cx);
        assert_eq!(w.find("find-text").value(), Some("query"));
        w.press("escape", cx);
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[gpui_kit::test]
fn image_controls(cx: &mut TestAppContext) {
    let (window, picture) = open(cx, |_, _| Picture {
        thumb: false,
        zoom: None,
        dark: true,
        error: None,
        _read: Task::ready(()),
        image: Some(Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::new(64, 48))]))),
    });
    cx.simulate_window_resize(window.into(), size(px(1280.), px(800.)));
    act(window, cx, |w, cx| {
        assert!(shown(w, "Image Preview"));
        w.click("actual", cx);
        assert_eq!(picture.read(cx).zoom, Some(1.));
        w.click("plus", cx);
        assert_eq!(picture.read(cx).zoom, Some(1.25));
        w.click("background", cx);
        assert!(!picture.read(cx).dark);
        w.click("fit", cx);
        assert!(picture.read(cx).zoom.is_none());
    });
}
