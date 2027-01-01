// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{super::Shell, Runs};
use crate::{
    paths::ApplicationPaths,
    route::{Route, Section},
    settings_page::file,
    testing::{act, connected, open, wait},
    usage::Statistics,
};
use dokime_client_internal::{CycleSummary, ExecutionDetail, ExecutionState, ExecutionSummary};
use dokime_protocol::{
    host::{EvaluatedOutcome, ExecutionOutcome, UnevaluatedOutcome, execution_outcome::Attribution},
    model::Termination,
};
use gpui_kit::{TestAppContext, Window, test::TestWindowExt};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    sync::{Arc, Mutex},
};

type Requests = Arc<Mutex<Vec<String>>>;

/// A server on this machine that accepts everything and keeps what it was sent.
fn server() -> (String, Requests) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let requests = Requests::default();
    let kept = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut text = String::new();
            let mut buffer = [0; 4096];
            loop {
                let read = stream.read(&mut buffer).unwrap();
                text.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
                let length = text.to_lowercase().lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok());
                let body = text.split_once("\r\n\r\n").map(|(_, body)| body.len());
                if read == 0 || body.is_some_and(|body| body >= length.unwrap_or_default()) {
                    break;
                }
            }
            kept.lock().unwrap().push(text);
            stream.write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n").unwrap();
        }
    });
    (address, requests)
}

fn statistics(root: &Path, address: &str, allowed: bool, until: &str) -> Statistics {
    Statistics::open(&ApplicationPaths::new(root), Some(address.into()), allowed, until.parse().unwrap())
}

#[gpui_kit::test]
fn nothing_leaves_before_a_yes_or_after_a_no(cx: &mut TestAppContext) {
    let dir = dokime_test_support::credentials::tempdir().unwrap();
    let paths = ApplicationPaths::new(dir.path());
    let (address, requests) = server();
    let sent = || requests.lock().unwrap().len();
    let state = dir.path().join("usage.json");
    let (transport, session, runtime) = cx.update(|cx| connected(dir.path(), cx));
    let (handle, shell) = open(cx, |w, cx| {
        let shell = Shell::new(session.clone(), transport, paths, Default::default(), w, cx);
        shell.settings.update(cx, |settings, _| settings.statistics = statistics(dir.path(), &address, true, "2099-12-31"));
        shell
    });
    let asked = |w: &mut Window| w.try_find("usage-accept").is_some();
    act(handle, cx, |w, cx| shell.update(cx, |shell, cx| shell.ask_usage(w, cx)));
    act(handle, cx, |w, _| assert!(!asked(w), "the first start does not ask"));
    act(handle, cx, |w, cx| {
        file::save(dir.path(), |_| ()).unwrap();
        shell
            .read(cx)
            .settings
            .clone()
            .update(cx, |settings, _| settings.statistics = statistics(dir.path(), &address, true, "2099-12-31"));
        shell.update(cx, |shell, cx| shell.ask_usage(w, cx));
    });
    wait(handle, cx, "the question", |w, _| asked(w));
    act(handle, cx, |w, cx| w.press("enter", cx));
    act(handle, cx, |w, cx| {
        assert!(asked(w), "Enter does not accept");
        w.press("escape", cx);
    });
    assert_eq!(file::load(dir.path()).unwrap().usage_statistics, Some(false));
    act(handle, cx, |w, cx| {
        assert!(!asked(w));
        shell.update(cx, |shell, cx| shell.ask_usage(w, cx));
    });
    act(handle, cx, |w, _| assert!(!asked(w), "a No is not asked again"));
    assert!(sent() == 0 && !state.exists());

    let show = |w: &mut Window, cx: &mut gpui_kit::App| {
        shell.update(cx, |shell, cx| shell.visit(Route::Settings(Section::Privacy), w, cx));
    };
    act(handle, cx, show);
    act(handle, cx, |w, cx| w.click("usage-statistics", cx));
    act(handle, cx, |w, cx| w.click("usage-accept", cx));
    assert_eq!(file::load(dir.path()).unwrap().usage_statistics, Some(true));
    wait(handle, cx, "the first report", |_, _| sent() == 1);
    let first = requests.lock().unwrap()[0].clone();
    assert!(first.starts_with("POST /v1/reports "));
    assert!(!first.to_lowercase().contains("user-agent"), "{first}");

    act(handle, cx, |w, cx| w.click("usage-statistics", cx));
    assert_eq!(file::load(dir.path()).unwrap().usage_statistics, Some(false));
    assert!(std::fs::read_to_string(&state).unwrap().contains(r#""days":{}"#));
    act(handle, cx, |w, cx| w.press("a", cx));
    assert_eq!(sent(), 1);

    // What Was Sent Can Still Be Deleted After the Collection Ended or a Policy Turned It Off.
    act(handle, cx, |_, cx| {
        let settings = shell.read(cx).settings.clone();
        settings.update(cx, |settings, cx| {
            settings.statistics = statistics(dir.path(), &address, false, "2026-12-31");
            settings.statistics.share(Some(true));
            cx.notify();
        });
    });
    act(handle, cx, |w, cx| w.click("Delete", cx));
    wait(handle, cx, "the deletion", |_, _| !state.exists());
    assert_eq!(sent(), 2, "only the deletion was sent");
    assert!(requests.lock().unwrap()[1].starts_with("POST /v1/delete "));
    let desktop = session.read_with(cx, |s, _| s.desktop.clone());
    runtime.block_on(desktop.shutdown()).unwrap();
}

#[test]
fn a_completed_run_counts_once() {
    let cycle = |id: &str, executions, running| CycleSummary {
        cycle_id: id.into(),
        execution_count: executions,
        running_count: running,
        ..Default::default()
    };
    let mut runs = Runs::default();
    assert_eq!(runs.changed([cycle("a", 2, 1)].iter()), ["a"]);
    assert!(runs.changed([cycle("a", 3, 2)].iter()).is_empty(), "a started run has not ended");
    assert_eq!(runs.changed([cycle("a", 3, 1), cycle("b", 1, 1)].iter()), ["a"]);

    let execution = |id: &str, outcome: Attribution, state: ExecutionState, seconds| ExecutionDetail {
        summary: Some(ExecutionSummary {
            execution_id: id.into(),
            state: state.into(),
            ..Default::default()
        }),
        outcome: Some(ExecutionOutcome { attribution: Some(outcome) }),
        finished_at: Some(prost_types::Timestamp { seconds, nanos: 0 }),
        ..Default::default()
    };
    let evaluated = || Attribution::Evaluated(EvaluatedOutcome::default());
    let stopped = UnevaluatedOutcome {
        termination: Termination::Interrupted.into(),
        ..Default::default()
    };
    let executions = [
        execution("earlier", evaluated(), ExecutionState::Sealed, 99),
        execution("done", evaluated(), ExecutionState::Closed, 100),
        execution("stopped", Attribution::NotEvaluated(stopped), ExecutionState::Sealed, 100),
    ];
    assert_eq!(runs.completed(&executions, 100), 1);
    assert_eq!(runs.completed(&executions, 100), 0);
}
