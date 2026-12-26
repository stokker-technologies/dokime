// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use crate::connection::host::Session as Host;
use std::{io::Write, path::PathBuf};
use tonic::Status;

pub(super) fn context(host: &Host) -> Result<dokime_client_internal::CallOptions, Status> {
    host.call_options().map_err(|_| Status::unavailable("Disconnected"))
}
pub(super) fn unavailable<T: Send + 'static>(data: &Projection<T>) -> Vec<SettingItem> {
    let reason = if data.loading() {
        "Loading…"
    } else if data.error.is_some() {
        "Could not load settings. Reopen Settings to retry."
    } else {
        "Connect to a backend to manage these settings."
    };
    vec![row("Backend", reason, None, |_| div())]
}

pub(super) fn write_private(path: PathBuf, bytes: &[u8]) -> Result<(), Status> {
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .create_new(true)
        .write(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|_| Status::internal("Cannot create file"))
}

impl Settings {
    pub(super) fn run(&mut self, work: impl Future<Output = Result<(), Status>> + Send + 'static, cx: &mut Context<Self>) {
        self.notice = None;
        client::unary(cx, work, |this, result, cx| {
            this.notice = result.err().map(|e| match crate::client::reason(&e) {
                super::install::INSTALL_DISABLED => super::install::INSTALL_DISABLED.to_owned(),
                _ => format!("The operation failed ({}). Check permissions and try again.", e.code()),
            });
            this.session.update(cx, |s, cx| s.invalidate(Change::Settings, cx));
            cx.notify();
        })
        .detach();
    }
    pub(super) fn choose<F: Future<Output = Result<(), Status>> + Send + 'static>(
        cx: &Context<Self>, save: Option<&'static str>, call: impl Fn(Host, PathBuf) -> F + 'static,
    ) -> RowAction {
        let call = Rc::new(call);
        Self::action(cx, move |this, _, cx| {
            let Some(host) = this.session.read(cx).client.clone() else { return };
            let call = call.clone();
            let paths = save.is_none().then(|| {
                cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some("Choose File".into()),
                })
            });
            let path = save.map(|name| cx.prompt_for_new_path(&this.paths.root, Some(name)));
            cx.spawn(async move |this, cx| {
                let result = if let Some(p) = paths {
                    p.await.ok().and_then(Result::ok).flatten().and_then(|paths| paths.into_iter().next())
                } else if let Some(p) = path {
                    p.await.ok().and_then(Result::ok).flatten()
                } else {
                    None
                };
                if let Some(path) = result {
                    let _ = this.update(cx, |this, cx| this.run(call(host, path), cx));
                }
            })
            .detach();
        })
    }
}
