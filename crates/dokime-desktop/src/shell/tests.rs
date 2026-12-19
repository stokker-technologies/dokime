// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{ApplicationPaths, CycleSummary, Shell};
use crate::testing::{act, connected, open};
use gpui_kit::{TestAppContext, component::WindowExt, test::TestWindowExt};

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
            assert_eq!(w.try_find("download").is_some(), phase == "Update Available");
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
        assert!(w.find("restart").visible());
        assert!(!updates.read(cx).restart);
        assert!(!shell.read(cx).stopping);
    });
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}
