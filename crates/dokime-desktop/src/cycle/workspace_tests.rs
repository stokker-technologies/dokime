// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Layout, Shell};
use crate::{
    connection::ConnectionSession,
    native_session::{DesktopSession, backend::Backend},
    notifications::Inbox,
    paths::ApplicationPaths,
    route::Route,
    state::Session,
    testing::{act, open},
};
use gpui_kit::{
    App, AppContext, Entity, InputEvent as _, ScrollDelta, TestAppContext, Window, WindowHandle,
    base::Root,
    point, px, size,
    test::{TestQueryExt, TestWindowExt},
};
use std::{
    env,
    path::Path,
    time::{Duration, Instant},
};

/// Turns the wheel over the middle of the window, on an execution page's scrolling column.
fn scroll(w: &mut Window, cx: &mut App, execution: &str, by: gpui_kit::Pixels) {
    let column = gpui_kit::ElementId::from(gpui_kit::SharedString::from(format!("sections-{execution}")));
    let position = point(w.find((column, "content")).bounds().left() + px(20.), w.viewport_size().height / 2.);
    w.dispatch_event(gpui_kit::MouseMoveEvent { position, ..Default::default() }.to_platform_input(), cx);
    let wheel = gpui_kit::ScrollEvent {
        position,
        delta: ScrollDelta::Pixels(point(px(0.), by)),
        ..Default::default()
    };
    w.dispatch_event(wheel.to_platform_input(), cx);
    w.render_frame(cx);
}

#[track_caller]
fn wait(handle: WindowHandle<Root>, cx: &mut TestAppContext, ready: impl Fn(&Window, &App) -> bool) {
    let start = Instant::now();
    let location = std::panic::Location::caller();

    loop {
        let mut done = false;
        act(handle, cx, |w, cx| {
            done = ready(w, cx);
            assert!(
                done || start.elapsed() < Duration::from_secs(25),
                "{}: {:?}",
                location,
                w.elements().iter().map(|e| (e.path().last().unwrap(), e.label(), e.visible())).collect::<Vec<_>>()
            );
        });
        if done {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn field(w: &mut Window, cx: &mut App, placeholder: &str, text: &str) {
    let field = w
        .elements()
        .into_iter()
        .find(|e| e.placeholder().is_some_and(|p| p.starts_with(placeholder)))
        .unwrap_or_else(|| panic!("Missing {placeholder}: {:?}", w.elements()));
    let id = field.path().last().unwrap().clone();
    w.within(field.path()[field.path().len() - 2].clone()).click(id, cx);
    w.input(text, cx)
}

// The library persists parameter choices under the application root, even with an embedded host.
fn workspace(cx: &mut TestAppContext, name: &str) -> Option<(WindowHandle<Root>, Entity<Shell>)> {
    let exe = env::current_exe().unwrap();
    if env::var_os("DOKIME_WORKSPACE_TEST").is_none() {
        let temp = dokime_test_support::credentials::tempdir().unwrap();
        let root = temp.path();
        assert!(
            dokime_runtime::process::command(exe)
                .args(["--exact", &format!("shell::workspace_tests::{name}"), "--ignored", "--nocapture"])
                .env("DOKIME_WORKSPACE_TEST", root)
                .env("DOKIME_APPLICATION_ROOT", root)
                .env("DOKIME_CREDENTIAL_NAMESPACE", dokime_test_support::credentials::under(root).as_str())
                .env_remove("DOKIME_REMOTE")
                .env_remove("DOKIME_OUTPUT_ROOT")
                .status()
                .unwrap()
                .success()
        );
        return None;
    }
    let root = env::var_os("DOKIME_WORKSPACE_TEST").unwrap();
    let root = Path::new(&root);
    let (handle, shell) = open(cx, |window, cx| {
        let connection = ConnectionSession::default();
        let desktop = DesktopSession::with_local_backend(connection.clone(), Backend::new(root.join("data")));
        let inbox = cx.new(|_| Inbox::load(root.join("notifications.json")));
        let session = cx.new(|cx| Session::new(desktop, connection.clone(), inbox, cx));
        Shell::new(session, connection, ApplicationPaths::new(root), Layout::default(), window, cx)
    });
    act(handle, cx, |w, cx| w.click("local", cx));
    wait(handle, cx, |w, _| w.try_find("new").is_some());
    Some((handle, shell))
}

fn connect_plugin(
    handle: WindowHandle<Root>, cx: &mut TestAppContext, session: &Entity<Session>, runtime: &tokio::runtime::Runtime,
) -> tokio::process::Child {
    let host = session.read_with(cx, |s, _| s.client.clone().unwrap());
    use harmos_protocol::host::{PluginPlacement, PluginRemote, PluginValue, plugin_placement};
    let bin = env::var_os("DOKIME_OBC_PLUGIN").map(std::path::PathBuf::from).unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug").join(format!("plugin-obc{}", env::consts::EXE_SUFFIX))
    });
    let (plugin, url) = runtime.block_on(async {
        let launches = harmos_runtime::plugin::grpc::Launches::new();
        let mut launch = launches.reserve("obc").await.unwrap();
        let mut command = tokio::process::Command::from(dokime_runtime::process::command(bin));
        command.envs(launch.environment()).kill_on_drop(true);
        let child = command.spawn().unwrap();
        let addr = tokio::time::timeout(Duration::from_secs(30), launch.announced()).await.unwrap().unwrap();
        launches.shutdown().await;
        (child, format!("http://{addr}"))
    });
    let placement = PluginPlacement {
        kind: Some(plugin_placement::Kind::Remote(PluginRemote { url })),
    };
    let options = dokime_client_internal::PluginsCreateOptions {
        context: crate::library::context(&host).unwrap(),
        ..Default::default()
    };
    runtime.block_on(host.client().plugins.create_with("desktop_plot", placement, PluginValue { enabled: true }, options)).unwrap();

    wait(handle, cx, |_, _| {
        runtime
            .block_on(host.client().suites.list_with(dokime_client_internal::SuitesListOptions {
                context: crate::library::context(&host).unwrap(),
                at: None,
            }))
            .is_ok_and(|r| r.values.iter().any(|s| !s.unavailable))
    });

    act(handle, cx, |w, cx| w.press("secondary-2", cx));
    wait(handle, cx, |w, _| w.try_find_by_label("OBC / Benchmark").is_some());
    plugin
}

#[gpui_kit::test]
fn cycle_and_case_embed_the_document_below_the_selection(cx: &mut TestAppContext) {
    use crate::cycle::{
        Cycle,
        data::{Node, Plan},
    };
    use dokime_client_internal as api;
    let root = tempfile::tempdir().unwrap();
    let (window, cycle) = open(cx, |w, cx| {
        let connection = ConnectionSession::default();
        let desktop = DesktopSession::attached(connection.clone());
        let inbox = cx.new(|_| Inbox::load(root.path().join("notifications.json")));
        let session = cx.new(|cx| Session::new(desktop, connection, inbox, cx));
        let route = Route::Cycle {
            cycle: "cycle".into(),
            case: None,
            execution: None,
            focus: false,
        };
        Cycle::new(session, route, w, cx)
    });
    let plan = cycle.read_with(cx, |cycle, _| cycle.plan.clone());
    plan.update(cx, |plan, cx| {
        plan.value = Some(Plan {
            cycle: api::CycleSummary {
                cycle_id: "cycle".into(),
                sealed: true,
                ..Default::default()
            },
            rows: vec![Node {
                case: api::CaseSummary {
                    case_id: "case".into(),
                    ..Default::default()
                },
                execution: Some(api::ExecutionDetail {
                    summary: Some(api::ExecutionSummary {
                        execution_id: "run".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                newest: true,
                ordinal: 1,
                title: "Voltage Check".into(),
            }],
            sealed_cases: 1,
        });
        cx.notify();
    });
    act(window, cx, |w, cx| {
        assert_eq!(w.find("document-notice").label(), Some("Loading Document"));
        cycle.update(cx, |cycle, cx| cycle.select(Some("new-run".into()), w, cx));
    });
    act(window, cx, |w, cx| {
        assert!(w.try_find("document-notice").is_none());
        assert!(gpui_kit::base::test_support::texts(w).iter().any(|t| t.visible() && t.text().starts_with("Selection unavailable")));
        cycle.update(cx, |cycle, cx| cycle.select(Some("case".into()), w, cx));
    });
    act(window, cx, |w, cx| {
        assert_eq!(w.find_all("document-notice").len(), 1);
        assert!(w.find("case-executions").bounds().bottom() < w.find("document-notice").bounds().top());
        cycle.update(cx, |cycle, cx| cycle.select(Some("run".into()), w, cx));
    });
    act(window, cx, |w, _| {
        assert!(w.try_find("case-executions").is_none());
        assert_eq!(w.find_all("document-notice").len(), 1);
    });
}

#[gpui_kit::test]
#[ignore = "Build plugin-obc before running this system test"]
fn workspace_grouping(cx: &mut TestAppContext) {
    let Some((handle, shell)) = workspace(cx, "workspace_grouping") else { return };
    let session = shell.read_with(cx, |s, _| s.session.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    cx.simulate_window_resize(handle.into(), size(px(840.), px(600.)));
    act(handle, cx, |w, cx| {
        shell.update(cx, |s, cx| s.visit(Route::Library, w, cx));
        w.render_frame(cx);
        assert!(w.try_find_by_label("Loading Suites…").is_some());
    });
    wait(handle, cx, |w, _| w.try_find_by_label("No Suites").is_some());
    act(handle, cx, |w, cx| w.press("secondary-1", cx));
    let mut plugin = connect_plugin(handle, cx, &session, &runtime);
    act(handle, cx, |w, cx| {
        assert_eq!(w.find("suite-obc.benchmark").expanded(), Some(true));
        assert!(w.find_all("configure").len() > 1);
        let top = w.find("suite-obc.benchmark").bounds().top();
        w.scroll("suites", ScrollDelta::Pixels(point(px(0.), px(-120.))), cx);
        assert!(w.find("suite-obc.benchmark").bounds().top() < top);
        w.scroll("suites", ScrollDelta::Pixels(point(px(0.), px(1200.))), cx);
        w.click("suite-obc.benchmark", cx);
        assert_eq!(w.find("suite-obc.benchmark").expanded(), Some(false));
        assert!(w.try_find_by_label("Plot Bench").is_none());
        assert!(w.try_find_by_label("Soak Run").is_some());
        field(w, cx, "Search Suites, Templates and Tags", "obc.benchmark Plot");
    });
    wait(handle, cx, |w, _| w.find_all("configure").len() == 1);
    act(handle, cx, |w, cx| {
        assert!(w.find_by_label("Plot Bench").visible());
        assert!(w.try_find_by_label("OBC / Soak").is_none());
        assert_eq!(w.find("suite-obc.benchmark").expanded(), Some(true));
        w.press("secondary-a", cx);
        w.press("backspace", cx);
    });
    wait(handle, cx, |w, _| w.try_find("suite-obc.benchmark").is_some_and(|e| e.expanded() == Some(false)));
    act(handle, cx, |w, cx| {
        w.press("secondary-1", cx);
        w.press("secondary-2", cx)
    });
    wait(handle, cx, |w, _| w.try_find("suite-obc.benchmark").is_some_and(|e| e.expanded() == Some(false)));
    act(handle, cx, |w, cx| w.press("secondary-k", cx));
    wait(handle, cx, |_, cx| !shell.read(cx).tests.read(cx).loading());
    act(handle, cx, |w, cx| w.input("Plot Bench", cx));
    act(handle, cx, |w, cx| w.press("enter", cx));
    wait(handle, cx, |w, _| w.try_find_by_label("Plot Bench").is_some_and(|e| e.selected() == Some(true) && e.visible()));
    act(handle, cx, |w, cx| {
        assert_eq!(w.find("suite-obc.benchmark").expanded(), Some(true));
        field(w, cx, "Search Suites, Templates and Tags", "Soak Run");
    });
    wait(handle, cx, |w, _| w.find_all("configure").len() == 1);
    act(handle, cx, |w, cx| {
        let row = w.find_by_label("Soak Run");
        w.click(row.path().last().unwrap().clone(), cx);
        field(w, cx, "Default · 14400 (4 h)", "bad");
        w.press("enter", cx);
        assert_eq!(w.find("dialog-submit").label(), Some("Next"));
        w.click(("reset", 0usize), cx);
        field(w, cx, "Default · 14400 (4 h)", "20");
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find("empty-cycles").is_some());
    act(handle, cx, |w, cx| {
        assert!(w.find("cases-to-add").visible());
        assert_eq!(w.find("dialog-submit").disabled(), Some(true));
        assert!(w.find("new-cycle").visible());
        w.click("back", cx);
        assert_eq!(w.find("dialog-submit").label(), Some("Next"));
        w.press("escape", cx);
    });
    wait(handle, cx, |w, _| w.try_find("dialog-submit").is_none());
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
    runtime.block_on(plugin.kill()).unwrap();
}

#[gpui_kit::test]
#[ignore = "Build plugin-obc before running this system test"]
fn workspace_flow(cx: &mut TestAppContext) {
    let Some((handle, shell)) = workspace(cx, "workspace_flow") else { return };
    let session = shell.read_with(cx, |s, _| s.session.clone());
    act(handle, cx, |w, cx| w.click("new", cx));
    act(handle, cx, |w, cx| {
        field(w, cx, "Default · 20", "OBC");
        w.click("dialog-submit", cx);
    });
    wait(handle, cx, |w, _| w.try_find_by_label("No Cases").is_some());
    let host = session.read_with(cx, |s, _| s.client.clone().unwrap());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut plugin = connect_plugin(handle, cx, &session, &runtime);
    act(handle, cx, |w, cx| w.press("alt-left", cx));
    wait(handle, cx, |w, _| w.try_find("menu-cycle").is_some());
    act(handle, cx, |w, cx| {
        w.click("menu-cycle", cx);
        let action = w.find_by_label("Add Cases");
        w.click(action.path().last().unwrap().clone(), cx);
    });
    wait(handle, cx, |w, _| w.try_find("clear-cycle").is_some() && w.try_find("suite-obc.benchmark").is_some());
    act(handle, cx, |w, cx| {
        w.click("suite-obc.benchmark", cx);
        w.click("suite-obc.benchmark", cx);
        let row = w.find_by_label("Plot Bench");
        w.within(row.path().last().unwrap().clone()).click("configure", cx);
        assert_eq!(w.find("dialog-submit").label(), Some("Next"));
        w.click("dialog-submit", cx);
    });
    wait(handle, cx, |w, _| w.try_find("dialog-submit").is_some_and(|e| e.disabled() != Some(true)));
    let cycles = || runtime.block_on(super::sidebar::cycles(host.clone())).unwrap();
    assert_eq!(cycles().len(), 1);
    assert_eq!(cycles()[0].case_count, 0);
    assert!(!cycles()[0].continue_automatically);
    act(handle, cx, |w, cx| {
        assert!(w.try_find("cases-to-add").is_none());
        field(w, cx, "Search Open Cycles", "no matching cycle");
        assert_eq!(w.find("dialog-submit").disabled(), Some(true));
        w.click("new-cycle", cx);
        field(w, cx, "Default · 20", "Plot Bench");
        w.click(("flag", 1usize), cx);
        // One footer row: its primary action creates the cycle and adds the cases to it.
        assert_eq!(w.find("dialog-submit").label(), Some("Create and Add"));
        assert_eq!(w.find("dialog-submit").bounds().size.height, w.find("back").bounds().size.height);
        w.click("dialog-submit", cx)
    });
    wait(handle, cx, |w, _| w.try_find("open-cycle").is_some());
    cx.executor().advance_clock(Duration::from_millis(500));
    wait(handle, cx, |w, _| w.try_find("open-cycle").is_some_and(|e| e.visible()));
    act(handle, cx, |w, cx| {
        assert!(w.try_find("suite-obc.benchmark").is_some());
        assert!(w.try_find("dialog-submit").is_none());
        w.click("open-cycle", cx);
    });
    let attempt =
        |w: &Window, ordinal: &str| w.elements().iter().any(|e| e.label().is_some_and(|label| label.starts_with(&format!("{ordinal} "))));
    wait(handle, cx, |w, _| attempt(w, "Execution 1"));
    let mut folder = 0usize;
    act(handle, cx, |w, cx| {
        folder = usize::from(w.find(("cycle-row", 0usize)).label() == Some("OBC"));
        assert_eq!(w.find(("cycle-row", folder)).label(), Some("Plot Bench"));
        w.click(("fold", folder), cx);
        assert!(!attempt(w, "Execution 1"));
        assert_eq!(w.find(("cycle-row", 1 - folder)).expanded(), Some(true));
        w.click(("fold", 1 - folder), cx);
        assert_eq!(w.find(("cycle-row", 1 - folder)).expanded(), Some(false));
        w.click(("fold", folder), cx);
    });
    wait(handle, cx, |w, _| attempt(w, "Execution 1"));
    act(handle, cx, |w, cx| {
        w.click("toggle-cycles", cx);
        assert!(!attempt(w, "Execution 1"));
        w.click("toggle-cycles", cx);
        w.click(("cycle-row", folder), cx);
        w.press("end", cx);
        w.press("home", cx);
        // Past its cycle and its case, which has a page of its own.
        for _ in 0..folder + 2 {
            w.press("down", cx)
        }
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find("Pause").is_some() && w.try_find("choice-0").is_some());
    act(handle, cx, |w, cx| {
        assert_eq!(w.find(("cycle-row", folder + 2)).selected(), Some(true));
        w.press("left", cx);
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find("case-executions").is_some());
    act(handle, cx, |w, cx| {
        w.press("right", cx);
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find("choice-0").is_some());
    let id = shell.read_with(cx, |s, cx| s.page.clone().downcast::<crate::cycle::Cycle>().unwrap().read(cx).selected.clone().unwrap());
    let plan = || {
        runtime
            .block_on(super::sidebar::cycles(host.clone()))
            .unwrap()
            .into_iter()
            .find(|c| c.metadata.as_ref().is_some_and(|m| m.label == "Plot Bench"))
            .unwrap()
    };
    assert_eq!(plan().running_count, 1);
    let mut height = px(0.);
    act(handle, cx, |w, cx| {
        height = w.find("Pause").bounds().size.height;
        assert_eq!(height, w.find("Stop").bounds().size.height);
        w.click("Pause", cx);
    });
    wait(handle, cx, |w, _| w.try_find("Resume").is_some_and(|e| e.disabled() != Some(true)));
    act(handle, cx, |w, cx| {
        assert_eq!(height, w.find("Resume").bounds().size.height);
        w.click("Resume", cx);
    });
    wait(handle, cx, |w, _| w.try_find("Pause").is_some());
    cx.update(|cx| cx.set_global(crate::settings_page::file::Density::Touch));
    cx.simulate_window_resize(handle.into(), size(px(800.), px(1280.)));
    act(handle, cx, |w, cx| {
        let offset = px(650.) - w.find("save-note").bounds().top();
        scroll(w, cx, &id, offset);
        assert_eq!(w.find("save-note").disabled(), Some(true));
        assert!(w.find("save-note").bounds().size.height >= px(48.));
        field(w, cx, "Add a Note", "Inspection complete");
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find_by_label("Inspection complete").is_some());
    let draft = |w: &Window| w.elements().into_iter().find(|e| e.placeholder() == Some("Add a Note")).unwrap();
    act(handle, cx, |w, cx| {
        let time = w.find("note-time");
        let clock = time.label().unwrap().split(" · ").next().unwrap().split_whitespace().last().unwrap();
        assert!(chrono::NaiveTime::parse_from_str(clock, "%H:%M:%S").is_ok());
        assert_eq!(draft(w).value().unwrap_or_default(), "");
        assert_eq!(draft(w).focused(), Some(true));
        assert!(w.find("edit-note").bounds().size.height >= px(48.));
        w.input("First line", cx);
        w.press("shift-enter", cx);
        w.input("Second line", cx);
        assert_eq!(draft(w).value(), Some("First line\nSecond line"));
        w.click("edit-note", cx);
        w.press("secondary-a", cx);
        w.input("Discard", cx);
        w.press("escape", cx);
        assert!(w.try_find("cancel-note").is_none());
        w.click("edit-note", cx);
        w.press("secondary-a", cx);
        w.input("Inspection passed", cx);
        w.click("save-edit", cx);
    });
    wait(handle, cx, |w, _| w.try_find_by_label("Inspection passed").is_some());
    act(handle, cx, |w, cx| {
        assert_eq!(draft(w).value(), Some("First line\nSecond line"));
        w.click("save-note", cx);
    });
    wait(handle, cx, |w, _| w.find_all("note-time").len() == 2);
    let execution = dokime_sdk::ExecutionNoteOwner {
        cycle_id: plan().cycle_id,
        execution_id: id.clone(),
    };
    let owner = dokime_sdk::AnnotationOwnerOwner {
        kind: Some(dokime_sdk::annotation_owner_owner::Kind::Execution(execution)),
    };
    let selection = dokime_client_internal::AnnotationSelection {
        owner: Some(dokime_sdk::AnnotationOwner { owner: Some(owner) }),
        include_context: false,
    };
    let options = dokime_client_internal::EvidenceNotesListOptions {
        context: crate::library::context(&host).unwrap(),
        ..Default::default()
    };
    let saved = runtime.block_on(host.client().evidence.notes.list_with(selection, options)).unwrap().notes;
    assert_eq!(saved.len(), 2);
    assert!(saved.iter().any(|n| n.message == "Inspection passed"));
    assert!(saved.iter().any(|n| n.message == "First line\nSecond line"));
    cx.simulate_window_resize(handle.into(), size(px(1200.), px(900.)));
    act(handle, cx, |w, cx| scroll(w, cx, &id, px(100000.)));
    act(handle, cx, |w, cx| w.click("choice-0", cx));
    wait(handle, cx, |w, _| w.try_find("new").is_some());
    assert_eq!(plan().result.unwrap().passed, 1);
    let scope = dokime_client_internal::DocumentScope {
        cycle_id: plan().cycle_id,
        execution_id: id.clone(),
        ..Default::default()
    };
    let options = dokime_client_internal::DocumentsGetOptions {
        context: crate::library::context(&host).unwrap(),
        structure_only: Some(true),
        ..Default::default()
    };
    let report = runtime.block_on(host.client().documents.get_with(scope, options)).unwrap();
    assert!(report.frames.iter().any(|f| matches!(f.frame.as_ref().and_then(|f|f.kind.as_ref()),
        Some(dokime_client_internal::document_frame_frame::Kind::Header(h)) if h.metadata.as_ref().is_some_and(|m|m.label=="Plot Bench")
    )));

    cx.simulate_window_resize(handle.into(), size(px(840.), px(600.)));
    act(handle, cx, |w, cx| {
        let start = Instant::now();
        for _ in 0..20 {
            w.render_frame(cx)
        }
        eprintln!("20 narrow execution frames {:?}", start.elapsed());
        let before = w.find("inline-report").bounds().top();
        scroll(w, cx, &id, px(-700.));
        assert!(w.find("inline-report").bounds().top() < before);
        scroll(w, cx, &id, px(-100000.));
        let report = w.find("inline-report");
        assert!(report.visible());
        // An ended execution shows its notes and takes no more.
        assert_eq!(w.find_all("note-time").len(), 2);
        assert!(w.try_find("save-note").is_none() && w.try_find("edit-note").is_none());
    });
    cx.simulate_window_resize(handle.into(), size(px(1280.), px(800.)));
    act(handle, cx, |w, cx| w.within(("cycle-row", folder + 1)).click(("new", folder + 1), cx));
    wait(handle, cx, |w, _| attempt(w, "Execution 2") && w.try_find("Stop").is_some());
    act(handle, cx, |w, cx| w.click("Stop", cx));
    wait(handle, cx, |w, _| w.try_find("new").is_some());
    // An older finished execution runs its case again too.
    act(handle, cx, |w, cx| {
        let older = w.elements().into_iter().find(|e| e.label().is_some_and(|label| label.starts_with("Execution 1 "))).unwrap();
        let Some(gpui_kit::ElementId::NamedInteger(_, row)) = older.path().last().cloned() else {
            panic!("Find the Older Execution's Row")
        };
        w.within(("cycle-row", row as usize)).click(("new", row as usize), cx)
    });
    wait(handle, cx, |w, _| attempt(w, "Execution 3") && w.try_find("Stop").is_some());
    act(handle, cx, |w, cx| w.click("Stop", cx));
    wait(handle, cx, |w, _| w.try_find("new").is_some());
    let stopped = runtime.block_on(crate::cycle::data::plan(host.clone(), plan().cycle_id)).unwrap();
    assert_eq!(stopped.rows.iter().map(|n| n.status().label()).collect::<Vec<_>>(), ["Passed", "Stopped", "Stopped"]);
    use dokime_client_internal as api;
    let context = crate::library::context(&host).unwrap();
    runtime.block_on(async {
        let cycles = &host.client().cycles;
        let metadata = dokime_sdk::Metadata {
            label: "Archive Sample".into(),
            ..Default::default()
        };
        let archive = cycles
            .create_with(
                vec![],
                metadata,
                false,
                "",
                "",
                api::CyclesCreateOptions {
                    context: context.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .cycle
            .unwrap()
            .cycle_id;
        let current = cycles.get_with(&archive, api::CyclesGetOptions { context: context.clone(), at: None }).await.unwrap();
        let mut value = current.value.unwrap();
        value.archived = true;
        cycles
            .set_with(
                archive,
                value,
                current.revision,
                api::CyclesSetOptions {
                    context: context.clone(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        cycles.seal_with(stopped.cycle.cycle_id.clone(), api::CyclesSealOptions { context, ..Default::default() }).await.unwrap();
    });
    act(handle, cx, |w, cx| w.press("secondary-1", cx));
    cx.simulate_window_resize(handle.into(), size(px(800.), px(1280.)));
    wait(handle, cx, |w, _| w.try_find(("page-row", 1usize)).is_some_and(|e| e.label() == Some("Earlier")));
    act(handle, cx, |w, cx| {
        assert_eq!(w.find(("page-row", 0usize)).label(), Some("OBC"));
        if w.find(("page-row", 1usize)).expanded() == Some(true) {
            w.click(("page-row", 1usize), cx)
        }
        assert!(w.try_find_by_label("Archive Sample").is_none());
        field(w, cx, "Search Cycles, Cases, Tests and Suites", "No Such Cycle");
    });
    wait(handle, cx, |w, _| w.try_find("clear-filters").is_some());
    act(handle, cx, |w, cx| w.click("clear-filters", cx));
    wait(handle, cx, |w, _| w.try_find(("page-row", 1usize)).is_some());
    act(handle, cx, |w, cx| {
        field(w, cx, "Search Cycles, Cases, Tests and Suites", "Archive Sample");
    });
    wait(handle, cx, |w, _| w.try_find_by_label("Archive Sample").is_some());
    act(handle, cx, |w, cx| {
        assert_eq!(w.find(("page-row", 0usize)).expanded(), Some(true));
        w.press("secondary-a", cx);
        w.press("backspace", cx);
        w.click("Status", cx);
        w.press("down", cx);
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find(("clear", 0usize)).is_some());
    act(handle, cx, |w, cx| {
        w.click(("clear", 0usize), cx);
        w.click("Date", cx);
        w.press("down", cx);
        w.press("down", cx);
        w.press("enter", cx);
    });
    wait(handle, cx, |w, _| w.try_find(("clear", 1usize)).is_some() && w.find_all("check").len() == 3);
    act(handle, cx, |w, cx| w.click(("clear", 1usize), cx));
    wait(handle, cx, |w, _| w.find_all("check").len() == 3);
    let attempts = |w: &Window| {
        w.find_all("check")
            .into_iter()
            .map(|e| {
                e.path()
                    .iter()
                    .find(|id| matches!(id, gpui_kit::ElementId::NamedInteger(name, _) if name.as_ref() == "page-row"))
                    .unwrap()
                    .clone()
            })
            .collect::<Vec<_>>()
    };
    act(handle, cx, |w, cx| {
        let first = attempts(w).remove(0);
        w.click(first, cx)
    });
    wait(handle, cx, |w, _| w.try_find(("record", 0usize)).is_some());
    act(handle, cx, |w, cx| {
        assert!(w.find("inline-report").visible() || w.find("inline-report").bounds().size.height > px(0.));
        w.click("Report.html", cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let report = dir.path().join("report.html");
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| Some(report.clone()));
    wait(handle, cx, |_, _| report.exists());
    assert!(std::fs::metadata(report).unwrap().len() > 0);
    act(handle, cx, |w, cx| w.press("secondary-1", cx));
    wait(handle, cx, |w, _| w.find_all("check").len() == 3);
    act(handle, cx, |w, cx| {
        for row in attempts(w) {
            w.within(row).click("check", cx);
        }
        w.click("compare", cx);
    });
    wait(handle, cx, |w, _| w.try_find(("detail", 1usize)).is_some());
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    act(handle, cx, |w, cx| {
        shell.update(cx, |s, cx| {
            s.visit(
                Route::Cycle {
                    cycle: "missing".into(),
                    case: None,
                    execution: None,
                    focus: false,
                },
                w,
                cx,
            )
        });
        w.render_frame(cx);
        assert!(w.try_find_by_label("Loading Cycle").is_some());
    });
    wait(handle, cx, |w, _| w.try_find_by_label("Cycle Unavailable").is_some());
    runtime.block_on(desktop.disconnect()).unwrap();
    wait(handle, cx, |w, _| w.try_find("local").is_some());
    runtime.block_on(desktop.shutdown()).unwrap();
    runtime.block_on(plugin.kill()).unwrap();
}
