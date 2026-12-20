// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

pub(crate) mod connection;

use crate::{
    client,
    connection::ConnectionSession,
    native_session::{DesktopSession, backend::Backend, storage::StorageRoot},
    notifications::Inbox,
    paths::{ApplicationPaths, DEFAULT_APPLICATION_ID},
    route,
    shell::Shell,
    state::Session,
    theme,
};
use gpui_kit::*;
use harmos_runtime::services::status::StatusLayer;
use std::fs::{self, File};
use tracing_subscriber::{Registry, prelude::*, reload};

pub(crate) static HOST_STATUS: std::sync::OnceLock<reload::Handle<Option<StatusLayer>, Registry>> = std::sync::OnceLock::new();

pub fn run() {
    let paths = ApplicationPaths::resolve(DEFAULT_APPLICATION_ID).expect("resolve application paths");
    fs::create_dir_all(paths.logs()).expect("create log directory");
    let instance =
        File::options().write(true).create(true).truncate(false).open(paths.root.join("desktop.lock")).expect("open desktop lock");
    if let Err(error) = instance.try_lock() {
        match error {
            std::fs::TryLockError::WouldBlock => return,
            std::fs::TryLockError::Error(error) => panic!("Lock desktop: {error}"),
        }
    }
    if crate::updates::finish(&paths, true) {
        return;
    }
    let log = paths.logs().join("desktop.log");
    let file = File::options().create(true).append(true).open(&log).expect("open desktop log");
    let (status, handle) = reload::Layer::new(None::<StatusLayer>);
    let _ = HOST_STATUS.set(handle);
    tracing_subscriber::registry()
        .with(status)
        .with(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with(tracing_subscriber::fmt::layer().with_ansi(false).with_writer(file))
        .init();
    let backend = StorageRoot::resolve(paths.root.clone(), 1_048_576).map(|storage| Backend {
        root: storage.path().to_owned(),
        log: Some(log),
    });
    let layout = crate::settings_page::file::load(&paths.root).unwrap_or_default().window;
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        theme::install(cx);
        client::init(cx);
        route::install(Some(&paths.root.join("keybindings")), cx);
        let connection = ConnectionSession::default();
        let desktop = DesktopSession::with_local_configuration(connection.clone(), backend);
        let inbox = cx.new(|_| Inbox::load(paths.root.join("notifications.json")));
        let session = cx.new(|cx| Session::new(desktop, connection.clone(), inbox, cx));
        let options = WindowOptions {
            window_bounds: Some(layout.bounds(cx)),
            window_min_size: Some(size(px(760.), px(560.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Dokime".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            #[cfg(windows)]
            window.on_next_frame(|_, _| set_icon());
            crate::touch::install(window, cx);
            cx.new(|cx| Shell::new(session, connection, paths, layout, window, cx))
        })
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}

#[cfg(windows)]
fn set_icon() {
    use windows::{
        Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::WindowsAndMessaging::*,
        },
        core::BOOL,
    };
    unsafe extern "system" fn apply(hwnd: HWND, _: LPARAM) -> BOOL {
        let mut pid = 0;
        // Only this process's visible top-level window owns the lifetime of these icons.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() && IsWindowVisible(hwnd).as_bool() {
                for (kind, size) in [(ICON_SMALL, 16), (ICON_BIG, 32)] {
                    if let Ok(icon) = CreateIconFromResourceEx(
                        include_bytes!("../../../dokime-gui/src-tauri/icons/64x64.png"),
                        true,
                        0x30000,
                        size,
                        size,
                        LR_DEFAULTCOLOR,
                    ) {
                        SendMessageW(hwnd, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
                    }
                }
            }
        }
        BOOL(1)
    }
    // EnumWindows calls apply synchronously without retaining a pointer.
    unsafe {
        let _ = EnumWindows(Some(apply), LPARAM(0));
    }
}
