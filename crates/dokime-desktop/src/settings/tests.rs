// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{ApplicationPaths, ConnectionSession, Route, Section, Session, Settings, Updates, file};
use crate::{
    native_session::{DesktopSession, backend::Backend},
    notifications::Inbox,
    testing::{act, open},
};
use gpui_kit::{AppContext, Focusable, TestAppContext, component::WindowExt, px, size, test::TestWindowExt};

#[gpui_kit::test]
fn dialog(cx: &mut TestAppContext) {
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let paths = ApplicationPaths::new(dir.path());
    let (handle, _) = open(cx, |_, _| gpui_kit::Empty);
    let mut content = None;
    act(handle, cx, |window, cx| {
        let connection = ConnectionSession::default();
        let desktop = DesktopSession::with_local_backend(connection.clone(), Backend::new(paths.root.join("store")));
        let inbox = cx.new(|_| Inbox::load(paths.root.join("notifications.json")));
        let session = cx.new(|cx| Session::new(desktop, connection.clone(), inbox, cx));
        let updates = cx.new(|cx| Updates::new(paths.clone(), &Default::default(), cx));
        content = Some(cx.new(|cx| Settings::new(session, paths, connection, updates, window, cx)));
    });
    let settings = content.unwrap();
    act(handle, cx, |w, cx| settings.update(cx, |s, cx| s.present(Some(Route::Settings(Section::Updates)), w, cx)));
    act(handle, cx, |w, cx| w.click("automatic", cx));
    assert!(!file::load(dir.path()).unwrap().updates.automatic);
    act(handle, cx, |w, cx| {
        assert!(w.find("changed-Update Automatically").visible());
        w.click("reset-Update Automatically", cx);
    });
    assert!(file::load(dir.path()).unwrap().updates.automatic);
    act(handle, cx, |w, cx| {
        assert!(w.try_find("changed-Update Automatically").is_none());
        w.focus(&settings.read(cx).state.focus_handle(cx), cx);
        w.input("Density", cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.find("Density").visible());
        assert!(w.try_find("automatic").is_none());
        w.press("secondary-a", cx);
        w.input("zoom", cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.find("row-Text Size").visible(), "a row is found by its extra words");
        w.press("secondary-a", cx);
        w.press("backspace", cx);
    });
    cx.simulate_window_resize(handle.into(), size(px(840.), px(560.)));
    act(handle, cx, |w, cx| {
        assert!(w.find("Density").bounds().top() >= w.find("row-Density").bounds().bottom());
        w.close_dialog(cx);
    });
    act(handle, cx, |w, cx| {
        settings.update(cx, |s, cx| {
            s.updates.update(cx, |u, cx| {
                u.policy = crate::updates::PolicySource::select(&s.personal.updates, Ok(Some(Default::default())));
                cx.notify();
            });
            s.present(Some(Route::Settings(Section::Updates)), w, cx);
        });
    });
    act(handle, cx, |w, cx| {
        assert_eq!(w.find("automatic").disabled(), Some(true));
        w.click("Check Now", cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.find("Updates disabled by your organization.").visible());
        w.close_all_dialogs(cx);
    });
    let desktop = settings.read_with(cx, |s, cx| s.session.read(cx).desktop.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(desktop.select(crate::native_session::BackendSelection::OwnedLocal)).unwrap();
    let wait = |cx: &mut TestAppContext, ready: fn(&Settings, &gpui_kit::App) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            cx.run_until_parked();
            if settings.read_with(cx, ready) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "backend did not respond");
            std::thread::yield_now();
        }
    };
    wait(cx, |s, cx| {
        s.host.read(cx).value.is_some()
            && s.secrets.read(cx).value.is_some()
            && s.plugins.read(cx).value.is_some()
            && s.remote.read(cx).value.is_some()
            && s.sources.read(cx).value.is_some()
    });
    let titles = [
        "Theme",
        "Saved Backends",
        "Assistant Access",
        "Update Automatically",
        "Share Usage Statistics",
        "Application Root",
        "Operator",
        "Report Points",
        "Shared Store",
        "Local Storage",
        "Remote Listener",
        "No Plugins Installed",
        "Stored Secrets",
    ];
    for (index, (section, _)) in super::SECTIONS.iter().enumerate() {
        act(handle, cx, |w, cx| settings.update(cx, |s, cx| s.present(Some(Route::Settings(*section)), w, cx)));
        act(handle, cx, |w, cx| {
            assert_eq!(settings.read(cx).state.read(cx).selected_index().page_ix, index);
            let title = gpui_kit::SharedString::from(format!("row-{}", titles[index]));
            assert!(w.find(title).visible());
            if index == 1 {
                w.scroll("Import Pairing", gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-400.))), cx);
            }
            w.close_dialog(cx);
        });
    }
    act(handle, cx, |w, cx| settings.update(cx, |s, cx| s.present(Some(Route::Settings(Section::Reports)), w, cx)));
    act(handle, cx, |w, cx| {
        w.click("Report Points", cx);
        w.press("secondary-a", cx);
        w.input("2048", cx);
        w.press("enter", cx);
    });
    wait(cx, |s, cx| {
        s.host.read(cx).value.as_ref().and_then(|v| v.value.as_ref()).and_then(|v| v.report).is_some_and(|v| v.plot_points == 2048)
    });
    act(handle, cx, |w, cx| {
        assert!(w.has_active_dialog(cx), "report editor closed settings");
        assert_eq!(w.find("Report Points").value(), Some("2048"));
        w.close_dialog(cx);
    });
    act(handle, cx, |w, cx| settings.update(cx, |s, cx| s.present(Some(Route::Settings(Section::Secrets)), w, cx)));
    act(handle, cx, |w, cx| w.click("Add Secret", cx));
    act(handle, cx, |w, cx| {
        w.click("secret-name", cx);
        w.input("Token", cx);
        w.click("secret-value", cx);
        w.input("temporary", cx);
        assert_eq!(w.find("secret-value").value(), None);
        w.press("escape", cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.try_find("secret-value").is_none());
        w.close_dialog(cx);
    });
    runtime.block_on(desktop.shutdown()).unwrap();
    act(handle, cx, |w, cx| settings.update(cx, |s, cx| s.present(Some(Route::Settings(Section::Appearance)), w, cx)));
    let path = dir.path().join("settings.toml");
    std::fs::write(&path, "theme = 'dark'").unwrap();
    cx.background_executor.advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    act(handle, cx, |w, _| assert_eq!(w.find("Theme").label(), Some("Dark")));
    std::fs::write(&path, "[broken").unwrap();
    cx.background_executor.advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
    act(handle, cx, |w, cx| {
        assert!(w.find("settings-error").visible());
        w.click("reset-Theme", cx);
    });
    assert_eq!(std::fs::read_to_string(path).unwrap(), "[broken");
}
