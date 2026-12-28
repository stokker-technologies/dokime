// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Arc, ArtifactMetadata, Artifacts, Header, Listing, Picture};
use crate::testing::{act, connected, open, wait};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{RenderImage, Task, TestAppContext, Window, WindowHandle, base::Root, px, size};

pub(super) fn shown(w: &Window, text: &str) -> bool {
    gpui_kit::base::test_support::texts(w).into_iter().any(|s| s.visible() && s.text() == text)
}

#[track_caller]
pub(super) fn wait_shown(window: WindowHandle<Root>, cx: &mut TestAppContext, text: &str) {
    wait(window, cx, text, |w, _| shown(w, text));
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
        assert!(w.find("find-text").bounds().top() > w.find("close-view").bounds().bottom());
        w.simulate_next_frame(cx);
        w.render_frame(cx);
        w.press("secondary-f", cx);
        w.input("query", cx);
        assert_eq!(w.find("find-text").value(), Some("query"));
        w.press("escape", cx);
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[gpui_kit::test]
fn folders(cx: &mut TestAppContext) {
    use gpui_kit::{ExternalPaths, FileDropEvent, InputEvent, MouseButton, component::WindowExt as _, test::TestEventExt};
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let (_, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let scope = || dokime_sdk::EvidenceScope {
        execution_id: Some("test".into()),
        ..Default::default()
    };
    let (handle, view) = open(cx, |w, cx| Artifacts::new(session.clone(), scope(), w.window_handle(), cx));
    let load = |view: &gpui_kit::Entity<Artifacts>, writable: bool, cx: &mut TestAppContext| {
        let files = view.read_with(cx, |v, _| v.files.clone());
        files.update(cx, |f, cx| {
            f.error = None;
            f.value = Some(Arc::new(Listing {
                writable,
                files: ["logs/a.txt", "b.txt"]
                    .map(|name| ArtifactMetadata {
                        artifact_id: name.into(),
                        filename: name.into(),
                        ..Default::default()
                    })
                    .into(),
            }));
            cx.notify()
        })
    };
    load(&view, true, cx);
    // A folder can be made at the top level and inside the selected one, never under a taken name.
    act(handle, cx, |w, cx| w.click("new-folder", cx));
    act(handle, cx, |w, cx| {
        w.input("logs", cx);
        w.click("dialog-submit", cx);
        assert!(shown(w, "An item with this name already exists here."));
        w.input(" 2", cx);
        w.press("enter", cx)
    });
    act(handle, cx, |w, cx| {
        assert!(shown(w, "logs 2"));
        w.click("new-folder", cx)
    });
    act(handle, cx, |w, cx| {
        w.input("inner", cx);
        w.click("dialog-submit", cx)
    });
    act(handle, cx, |w, _| assert!(w.find("/logs 2/inner").bounds().top() > w.find("/logs 2").bounds().top()));
    // Each transfer has its own notice by the path it goes to, so a drop on a folder and one beside it leave two.
    let paths = ExternalPaths(vec![dir.path().join("note.txt")].into());
    std::fs::write(dir.path().join("note.txt"), "x").unwrap();
    for (target, notices) in [("new-folder", 1), ("/logs", 2)] {
        let paths = paths.clone();
        act(handle, cx, |w, cx| {
            let bounds = w.find(target).bounds();
            // Left of the New Folder button is the card's own header.
            let position = if target == "new-folder" { bounds.origin + gpui_kit::point(px(-40.), px(8.)) } else { bounds.center() };
            for event in
                [FileDropEvent::Entered { position, paths }, FileDropEvent::Pending { position }, FileDropEvent::Submit { position }]
            {
                w.dispatch_event(event.to_platform_input(), cx);
            }
        });
        act(handle, cx, |w, cx| assert_eq!(w.notifications(cx).len(), notices));
    }
    let drag = |w: &mut Window, cx: &mut gpui_kit::App, from: &'static str, to: &'static str| {
        let (from, to) = (w.find(from).bounds().center(), w.find(to).bounds().center());
        w.pointer_down(from, MouseButton::Left, cx);
        w.pointer_move(from + gpui_kit::point(px(8.), px(8.)), Some(MouseButton::Left), cx);
        w.pointer_move(to, Some(MouseButton::Left), cx);
        w.pointer_up(to, MouseButton::Left, cx);
    };
    // The host answers the drag; it does not know this execution's file, which stays where it was.
    act(handle, cx, |w, cx| drag(w, cx, "b.txt", "/logs 2"));
    wait(handle, cx, "third notice", |w, cx| w.notifications(cx).len() == 3);
    // Folders made survive leaving the page, and a read-only execution offers none of this.
    let (handle, view) = open(cx, |w, cx| Artifacts::new(session.clone(), scope(), w.window_handle(), cx));
    load(&view, true, cx);
    act(handle, cx, |w, _| assert!(shown(w, "inner")));
    load(&view, false, cx);
    act(handle, cx, |w, _| assert!(w.try_find("new-folder").is_none() && w.try_find("upload").is_none()));
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[gpui_kit::test]
fn image_controls(cx: &mut TestAppContext) {
    let (window, picture) = open(cx, |_, _| Picture {
        header: Some(Header::new("a.png", |_| {})),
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
