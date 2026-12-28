// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{ApplicationPaths, CycleSummary, Shell};
use crate::testing::{act, connected, open};
use gpui_kit::{
    TestAppContext,
    component::WindowExt,
    px, size,
    test::{TestQueryExt, TestWindowExt},
};

#[gpui_kit::test]
fn update_badge_and_restart(cx: &mut TestAppContext) {
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let paths = ApplicationPaths::new(dir.path());
    let (transport, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let (handle, shell) = open(cx, |w, cx| Shell::new(session.clone(), transport, paths, Default::default(), w, cx));
    let updates = shell.read_with(cx, |shell, _| shell.updates.clone());
    for phase in ["Downloading Update…", "Installing Update…", "Update Available"] {
        updates.update(cx, |u, cx| u.preview(phase, cx));
        act(handle, cx, |w, cx| {
            assert_eq!(w.find("update-badge").label(), Some(phase));
            w.click("update-badge", cx);
        });
        act(handle, cx, |w, cx| {
            assert!(w.find(phase).visible());
            assert_eq!(w.try_find("dialog-submit").is_some(), phase == "Update Available");
            if phase == "Update Available" {
                w.click("skip", cx);
            } else {
                w.close_dialog(cx);
            }
        });
    }
    assert_eq!(crate::settings_page::file::load(dir.path()).unwrap().updates.skip.as_deref(), Some("1.0.0"));
    let cycles = shell.read_with(cx, |s, _| s.cycles.clone());
    cycles.update(cx, |c, _| c.value = Some(vec![CycleSummary { running_count: 1, ..Default::default() }]));
    updates.update(cx, |u, cx| u.preview("Restart to Update", cx));
    act(handle, cx, |w, cx| w.click("update-badge", cx));
    act(handle, cx, |w, cx| {
        assert!(w.find("execution-wait").visible());
        assert_eq!(w.find("dialog-submit").label(), Some("Restart Now"));
        assert!(!updates.read(cx).restart);
        assert!(!shell.read(cx).stopping);
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[gpui_kit::test]
fn a_wrong_keybinding_is_shown(cx: &mut TestAppContext) {
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let paths = ApplicationPaths::new(dir.path());
    let (transport, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    std::fs::write(dir.path().join("user.toml"), "[Global]\n\"secondary-j\" = \"Unknown\"\n").unwrap();
    let (handle, _) = open(cx, |w, cx| {
        crate::keymap::bind(Some(dir.path()), cx);
        Shell::new(session.clone(), transport, paths, Default::default(), w, cx)
    });
    act(handle, cx, |w, cx| {
        assert_eq!(session.read(cx).inbox.read(cx).unread(), 1);
        assert!(w.try_find("notification").is_some());
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[gpui_kit::test]
fn palette(cx: &mut TestAppContext) {
    use crate::route::Route;
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let paths = ApplicationPaths::new(dir.path());
    let (transport, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let host = session.read_with(cx, |s, _| s.client.clone().unwrap());
    let metadata = dokime_sdk::Metadata {
        label: "Thermal Ramp".into(),
        ..Default::default()
    };
    let options = dokime_client_internal::CyclesCreateOptions {
        context: crate::library::context(&host).unwrap(),
        ..Default::default()
    };
    let cycle = runtime.block_on(host.client().cycles.create_with(vec![], metadata, false, "", "", options)).unwrap().cycle.unwrap();
    let (handle, shell) = open(cx, |w, cx| Shell::new(session.clone(), transport, paths, Default::default(), w, cx));
    cx.simulate_window_resize(handle.into(), size(px(800.), px(1280.)));
    act(handle, cx, |w, cx| {
        assert!(w.find("connection-status").label().unwrap().ends_with("Reconnecting"));
        session.update(cx, |s, cx| {
            s.stale = false;
            cx.notify();
        });
        // A narrow window keeps the sidebar in place; its one toggle folds it to a rail of icons.
        assert!(w.find("toggle-cycles").visible());
        assert!(w.find("sidebar-brand").bounds().right() < px(400.));
        w.click("toggle-sidebar", cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.find("connection-status").label().unwrap().ends_with("Connected"));
        assert!(w.try_find("toggle-cycles").is_none());
        assert!(w.find("Notifications").visible());
        assert!(w.find("Theme").visible());
        assert!(w.find("Settings").visible());
        w.press("escape", cx);
    });
    act(handle, cx, |w, cx| w.press("secondary-k", cx));
    act(handle, cx, |w, cx| {
        assert!(w.find("command").visible());
        w.press("down", cx);
        w.press("up", cx);
        w.scroll("command", gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-300.))), cx);
        w.input("console TOG", cx);
    });
    act(handle, cx, |w, cx| w.press("enter", cx));
    act(handle, cx, |w, cx| {
        assert!(w.find("follow").visible());
        assert!(w.try_find("command").is_none());
        w.click("command-palette", cx);
    });
    act(handle, cx, |w, cx| w.input("no such result", cx));
    act(handle, cx, |w, cx| {
        assert!(!w.elements().iter().any(|e| e.role() == Some(gpui_kit::Role::ListBoxOption)));
        w.press("escape", cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.try_find("command").is_none());
        assert!(shell.read(cx).focus.is_focused(w));
        w.press("secondary-p", cx);
    });
    act(handle, cx, |w, cx| w.click("console", cx));
    act(handle, cx, |w, cx| {
        assert!(w.try_find("command").is_none());
        assert!(w.find("follow").visible());
        w.press("secondary-p", cx);
    });
    act(handle, cx, |w, cx| w.input("keyboard shortcuts", cx));
    act(handle, cx, |w, cx| w.press("enter", cx));
    act(handle, cx, |w, cx| {
        assert!(w.has_active_dialog(cx));
        w.press("escape", cx);
    });
    while shell.read_with(cx, |s, cx| s.cycles.read(cx).loading()) {
        cx.run_until_parked();
        std::thread::yield_now();
    }
    act(handle, cx, |w, cx| w.press("secondary-k", cx));
    act(handle, cx, |w, cx| w.input("ramp THERM", cx));
    act(handle, cx, |w, cx| {
        let row = w.elements().into_iter().find(|e| e.label() == Some("Thermal Ramp")).unwrap();
        assert!(row.visible());
        w.click(row.path().last().unwrap().clone(), cx);
    });
    act(handle, cx, |w, cx| {
        assert!(w.try_find("command").is_none());
        assert!(matches!(&shell.read(cx).history.current,Route::Cycle{cycle:id,..} if id==&cycle.cycle_id));
        w.click("console", cx);
    });
    use dokime_client_internal as api;
    let mut running = cycle.clone();
    running.running_count = 1;
    shell.update(cx, |s, cx| {
        s.cycles.update(cx, |cycles, _| cycles.value = Some(vec![running.clone()]));
        s.watch_runs(cx);
    });
    let plan = shell.read_with(cx, |s, _| s.tree.live[&cycle.cycle_id].clone());
    while plan.read_with(cx, |p, _| p.loading()) {
        cx.run_until_parked();
        std::thread::yield_now();
    }
    plan.update(cx, |plan, cx| {
        let execution = api::ExecutionDetail {
            summary: Some(api::ExecutionSummary {
                execution_id: "attempt".into(),
                state: api::ExecutionState::Open.into(),
                ..Default::default()
            }),
            live_state: Some(api::LiveExecutionState::Stepping.into()),
            progress: Some(dokime_protocol::model::ExecutionProgressValue {
                completed: 1,
                total: 4,
                ..Default::default()
            }),
            ..Default::default()
        };
        let node = crate::cycle::data::Node {
            case: Default::default(),
            execution: Some(execution),
            newest: true,
            ordinal: 1,
            title: "Ramp Up".into(),
        };
        plan.value = Some(crate::cycle::data::Plan {
            cycle: running,
            rows: vec![node],
            sealed_cases: 0,
        });
        cx.notify();
    });
    act(handle, cx, |w, cx| {
        assert!(w.try_find("follow").is_none());
        assert_eq!(w.find("run").label(), Some("Running · Thermal Ramp / Ramp Up / 25%"));
        w.click("run", cx);
    });
    act(handle, cx, |_, cx| {
        assert!(matches!(&shell.read(cx).history.current,Route::Cycle{execution:Some(id),focus:false,..} if id=="attempt"))
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[gpui_kit::test]
fn text_size_and_touch(cx: &mut TestAppContext) {
    use crate::settings_page::file::{self, Density};
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let paths = ApplicationPaths::new(dir.path());
    file::save(dir.path(), |p| p.density = Density::Comfortable).unwrap();
    let (transport, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let (handle, _) = open(cx, |w, cx| Shell::new(session.clone(), transport, paths, Default::default(), w, cx));
    cx.simulate_window_resize(handle.into(), size(px(1280.), px(800.)));
    for (key, percent) in [("secondary-+", 110), ("secondary-=", 120), ("secondary--", 110), ("secondary-0", 100)] {
        act(handle, cx, |w, cx| w.press(key, cx));
        assert_eq!(file::load(dir.path()).unwrap().text_size, percent);
        act(handle, cx, |w, _| assert_eq!(w.rem_size(), px(15. * f32::from(percent) / 100.)));
    }
    act(handle, cx, |w, cx| w.press("secondary-,", cx));
    act(handle, cx, |w, cx| w.click("zoom-in", cx));
    act(handle, cx, |w, cx| {
        assert!(w.find("changed-Text Size").visible());
        w.click("reset-Text Size", cx);
    });
    act(handle, cx, |w, cx| w.click("Density", cx));
    act(handle, cx, |w, cx| {
        assert!(w.find("popup-menu").visible());
        w.press("up", cx);
        w.press("enter", cx);
    });
    cx.simulate_window_resize(handle.into(), size(px(800.), px(1280.)));
    act(handle, cx, |w, cx| {
        assert_eq!(w.find("Density").label(), Some("Touch"));
        assert!(w.find("zoom-in").bounds().size.height >= px(48.));
        assert!(w.find("Density").bounds().top() >= w.find("row-Density").bounds().bottom());
        w.close_dialog(cx);
    });
    act(handle, cx, |w, _| {
        assert!(w.find("command-palette").bounds().size.height >= px(48.));
        assert_eq!(w.rem_size(), px(17.));
    });
    let personal = file::load(dir.path()).unwrap();
    assert_eq!(personal.text_size, 100);
    assert_eq!(personal.density, Density::Touch);
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}
