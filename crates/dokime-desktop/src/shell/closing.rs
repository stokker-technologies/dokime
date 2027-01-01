// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::Shell;
use crate::{client, components::Confirm};
use gpui_kit::*;

impl Shell {
    pub(super) fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stopping {
            return;
        }
        if self.running(cx) > 0 {
            let owner = cx.weak_entity();
            Confirm {
                title: "Stop the Run and Quit?".into(),
                description: "Dokime will stop the running execution and save its evidence.".into(),
                action: "Stop and Quit".into(),
                destructive: true,
            }
            .open(window, cx, move |window, cx| {
                let _ = owner.update(cx, |this, cx| this.stop(window, cx));
            });
        } else {
            self.stop(window, cx);
        }
    }

    fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.stopping {
            return;
        }
        self.stopping = true;
        self.layout.save(&self.paths, window);
        self.settings.read(cx).statistics.save();
        let desktop = self.session.read(cx).desktop.clone();
        let handle = window.window_handle();
        self.deadline = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(dokime_runtime::PLUGINS_TIMEOUT + dokime_runtime::STOP_GRACE).await;
            let _ = handle.update(cx, |_, window, cx| {
                Confirm {
                    title: "Exit Without Finishing?".into(),
                    description: "Dokime is still saving evidence. The next start seals unfinished executions.".into(),
                    action: "Exit Without Finishing".into(),
                    destructive: true,
                }
                .open(window, cx, move |_, cx| {
                    let _ = this.update(cx, |this, cx| this.session.read(cx).desktop.abandon());
                });
            });
        }));
        let paths = self.paths.clone();
        let restart = self.updates.read(cx).restart;
        client::unary(
            cx,
            async move {
                let result = desktop.shutdown().await;
                if result.is_ok() {
                    let _ = tokio::task::spawn_blocking(move || crate::updates::finish(&paths, restart)).await;
                }
                result
            },
            move |this, result, cx| {
                this.deadline = None;
                this.stopping = false;
                let _ = handle.update(cx, |_, window, cx| match result {
                    Ok(_) => window.remove_window(),
                    Err(error) => {
                        tracing::error!(?error, "Stop backend");
                        Confirm {
                            title: "Stop Failed".into(),
                            description: "Evidence may be incomplete. Cancel to keep Dokime open and retry.".into(),
                            action: "Exit Without Finishing".into(),
                            destructive: true,
                        }
                        .open(window, cx, |window, _| window.remove_window());
                    }
                });
            },
        )
        .detach();
        cx.notify();
    }
}
