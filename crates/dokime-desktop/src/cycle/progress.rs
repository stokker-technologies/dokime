// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;

pub(super) struct Progress {
    pub(super) detail: Entity<Projection<api::ExecutionsGetResponse>>,
    frame: Option<api::ProgressWatchResponse>,
    watch: Option<Task<()>>,
    _timer: Task<()>,
}

impl Progress {
    pub fn new(session: &Entity<Session>, id: String, cx: &mut Context<Self>) -> Self {
        let name = id.clone();
        let detail = Projection::load(
            session,
            &[Change::Runtime],
            move |h| {
                let name = name.clone();
                async move {
                    h.client()
                        .executions
                        .get_with(
                            name,
                            api::ExecutionsGetOptions {
                                context: data::options(&h)?,
                                ..Default::default()
                            },
                        )
                        .await
                }
            },
            cx,
        );
        cx.observe(&detail, |_, _, cx| cx.notify()).detach();
        let timer = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                if this
                    .update(cx, |this, cx| {
                        if this.execution(cx).is_some_and(|e| e.started_at.is_some() && e.finished_at.is_none()) {
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut progress = Self {
            detail,
            frame: None,
            watch: None,
            _timer: timer,
        };
        if let Some(h) = session.read(cx).client.clone() {
            progress.follow(h, id, cx)
        }
        progress
    }

    fn follow(&mut self, h: host::Session, id: String, cx: &mut Context<Self>) {
        let (host, name) = (h.clone(), id.clone());
        self.watch = Some(client::follow(
            cx,
            async move {
                host.client()
                    .executions
                    .progress
                    .watch_with(
                        name,
                        api::ExecutionsProgressWatchOptions {
                            context: data::options(&host)?,
                            ..Default::default()
                        },
                    )
                    .await
            },
            move |this, result, cx| match result {
                Ok(frame) => {
                    if frame.sealed {
                        this.watch = None
                    }
                    this.frame = Some(frame);
                    cx.notify()
                }
                Err(_) if !h.cancellation().is_cancelled() => {
                    let (host, name) = (h.clone(), id.clone());
                    this.watch = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                        let _ = this.update(cx, |this, cx| this.follow(host, name, cx));
                    }));
                }
                _ => (),
            },
        ))
    }

    pub fn step(&self, cx: &App) -> Option<Div> {
        let mut row = v_flex().gap_2();
        if let Some(e) = self.execution(cx)
            && let Some(p) = self.frame.as_ref().and_then(|f| f.value.as_ref()).or(e.progress.as_ref())
        {
            let show_label = e.finished_at.is_none() && !p.label.trim().is_empty();
            if !show_label && p.total == 0 {
                return None;
            }
            if show_label {
                row = row.child(p.label.clone())
            }
            if p.total > 0 {
                let done = p.completed.min(p.total);
                row = row.child(
                    h_flex()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .rounded_full()
                                .overflow_hidden()
                                .bg(cx.theme().muted)
                                .h_2()
                                .child(div().h_full().bg(cx.theme().primary).w(relative(done as f32 / p.total as f32))),
                        )
                        .child(div().text_sm().child(format!("{done}/{}", p.total))),
                );
            }
            return Some(row);
        }
        None
    }
    pub fn execution<'a>(&'a self, cx: &'a App) -> Option<&'a api::ExecutionDetail> {
        self.detail.read(cx).value.as_ref()?.execution.as_ref()
    }

    pub fn label<'a>(&'a self, cx: &'a App) -> Option<&'a str> {
        let label = &self.detail.read(cx).value.as_ref()?.value.as_ref()?.label;
        (!label.trim().is_empty()).then_some(label)
    }
}

impl Render for Progress {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = h_flex().gap_2().items_center().text_sm().text_color(cx.theme().muted_foreground);
        if let Some(e) = self.execution(cx) {
            let status = model::execution_status(e);
            let (label, tone) = if e.controls.as_ref().is_some_and(|c| c.stop_requested) {
                ("Stopping", model::Tone::Warning)
            } else if e.controls.as_ref().is_some_and(|c| c.paused) {
                ("Paused", model::Tone::Warning)
            } else {
                (status.label(), status.tone())
            };
            row = row.child(crate::components::tone_pill(label, tone, cx));
            let mut parts = vec![model::progress(e, &[], Some(&std::time::SystemTime::now().into()))];
            if let Some(p) = self.frame.as_ref().and_then(|f| f.value.as_ref()).or(e.progress.as_ref())
                && e.finished_at.is_none()
                && p.total > 0
            {
                parts.push(format!("{}/{}", p.completed, p.total))
            }
            parts.retain(|p| !p.is_empty());
            row = row.child(parts.join(" · "));
        }
        row
    }
}
