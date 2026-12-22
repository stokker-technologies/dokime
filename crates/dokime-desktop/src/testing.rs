// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{App, AppContext, Context, Entity, Render, TestAppContext, Window, WindowHandle, base::Root, px, size, test::TestWindowExt};

pub(crate) fn open<T: Render>(
    cx: &mut TestAppContext, make: impl FnOnce(&mut Window, &mut Context<T>) -> T,
) -> (WindowHandle<Root>, Entity<T>) {
    // The local host delivers RPC responses from Tokio workers.
    cx.background_executor.allow_parking();
    cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::install(cx);
        crate::client::init(cx);
        crate::route::install(None, cx);
    });
    let mut content = None;
    let handle = cx.open_window(size(px(1200.), px(900.)), |window, cx| {
        let view = cx.new(|cx| make(window, cx));
        content = Some(view.clone());
        Root::new(view, window, cx)
    });
    (handle, content.unwrap())
}

pub(crate) fn act(handle: WindowHandle<Root>, cx: &mut TestAppContext, action: impl FnOnce(&mut Window, &mut App)) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.render_frame(cx);
        action(window, cx)
    })
    .unwrap();
    cx.run_until_parked();
}

/// Draws frames until `ready`. What it waits for comes from other threads, which a busy machine may
/// take long to run, so the limit is only there to end a test that hangs.
#[track_caller]
pub(crate) fn wait(handle: WindowHandle<Root>, cx: &mut TestAppContext, what: &str, mut ready: impl FnMut(&mut Window, &mut App) -> bool) {
    let start = std::time::Instant::now();
    loop {
        let mut done = false;
        act(handle, cx, |w, cx| done = ready(w, cx));
        if done {
            return;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(60), "missing {what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub(crate) fn connected(
    root: &std::path::Path, cx: &mut App,
) -> (crate::connection::ConnectionSession, Entity<crate::state::Session>, tokio::runtime::Runtime) {
    use crate::{
        connection::ConnectionSession,
        native_session::{BackendSelection, DesktopSession, backend::Backend},
        notifications::Inbox,
        state::Session,
    };
    let transport = ConnectionSession::default();
    let desktop = DesktopSession::with_local_backend(transport.clone(), Backend::new(root.join("store")));
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let status = runtime.block_on(desktop.select(BackendSelection::OwnedLocal)).unwrap();
    let host = transport.lease(&status.connection.generation).unwrap().client();
    let inbox = cx.new(|_| Inbox::load(root.join("notifications.json")));
    let session = cx.new(|cx| {
        let mut session = Session::new(desktop, transport.clone(), inbox, cx);
        session.client = Some(host);
        session
    });
    (transport, session, runtime)
}
