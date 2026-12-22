// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    client,
    connection::host,
    settings_page::control_height,
    state::{Change, Session},
};
use component::{
    ActiveTheme, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use dokime_client_internal::{PageRequest, StatusTraceEventsListOptions, StatusTraceEventsWatchOptions};
use gpui_kit::*;
use harmos_protocol::{host::status::Event, model::Position};
use std::{collections::VecDeque, sync::Arc, time::Duration};

const LIMIT: usize = 100_000;
const BYTES: u64 = 262_144;
const EVENTS: u32 = 256;

#[derive(Default)]
struct Lines {
    rows: VecDeque<(String, Arc<str>)>,
    first: usize,
    visible: VecDeque<usize>,
    filter: String,
}

impl Lines {
    fn push(&mut self, line: String) {
        if self.rows.len() == LIMIT {
            self.rows.pop_front();
            if self.visible.front() == Some(&self.first) {
                self.visible.pop_front();
            }
            self.first += 1;
        }
        let key = line.to_lowercase();
        if key.contains(&self.filter) {
            self.visible.push_back(self.first + self.rows.len());
        }
        self.rows.push_back((line, key.into()));
    }

    fn apply_filter(&mut self, filter: String, mut matches: VecDeque<usize>, end: usize) {
        self.filter = filter;
        // Account for evictions and new arrivals while the background scan ran.
        while matches.front().is_some_and(|id| *id < self.first) {
            matches.pop_front();
        }
        self.visible = matches;
        self.visible.extend(
            self.rows
                .iter()
                .enumerate()
                .skip(end.saturating_sub(self.first))
                .filter_map(|(i, (_, key))| key.contains(&self.filter).then_some(self.first + i)),
        );
    }

    fn append(&mut self, events: Vec<Event>) {
        for event in events {
            let Some(source) = source(&event) else { continue };
            let timestamp = event
                .observed_at
                .and_then(|at| time::OffsetDateTime::from_unix_timestamp(at.seconds).ok())
                .map(|t| t.to_offset(crate::document::local_offset(t.unix_timestamp())))
                .map(|t| format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second()))
                .unwrap_or_default();
            self.push(format!("{timestamp}  {:<5}  {source}  {}", event.level, event.message.replace(['\r', '\n'], " ")));
        }
    }
}

/// Who a console line speaks for: Dokime's own targets, and plugin output under the plugin's id.
/// Framework and library logs (GPUI, Harmos internals) stay in the log file only.
fn source(event: &Event) -> Option<&str> {
    if event.target.starts_with("harmos::plugin") {
        return Some(event.fields.get("plugin").map_or("plugin", String::as_str));
    }
    (event.target.starts_with("dokime")).then_some(event.target.as_str())
}

async fn snapshot(host: host::Session) -> Result<(Lines, Position), tonic::Status> {
    let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
    let mut lines = Lines::default();
    let mut at = None;
    let mut page_token = String::new();
    loop {
        let page = Some(PageRequest {
            page_size: EVENTS,
            max_bytes: BYTES,
            page_token: page_token.clone(),
        });
        let options = StatusTraceEventsListOptions {
            at: at.clone(),
            page,
            context: context.clone(),
        };
        let reply = host.client().status.trace_events.list_with(options).await?;
        let position = reply.resolved_at.ok_or_else(|| tonic::Status::data_loss("Missing trace position"))?;
        if at.as_ref().is_some_and(|old| old != &position) {
            return Err(tonic::Status::data_loss("Trace history changed"));
        }
        lines.append(reply.events);
        if reply.next_page_token.is_empty() {
            return Ok((lines, position));
        }
        if reply.next_page_token == page_token {
            return Err(tonic::Status::data_loss("Trace page repeated"));
        }
        at = Some(position);
        page_token = reply.next_page_token;
    }
}

pub struct Console {
    pub(super) visible: bool,
    pub(super) unseen: usize,
    session: Entity<Session>,
    lines: Lines,
    filter: Entity<InputState>,
    follow: bool,
    scroll: UniformListScrollHandle,
    stream: Option<Task<()>>,
    search: Option<Task<()>>,
    error: Option<String>,
}

impl Console {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter Logs"));
        cx.subscribe(&filter, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search(input.read(cx).value().to_lowercase(), cx);
            }
        })
        .detach();
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            if *change == Change::Connection {
                this.stream = None;
                this.unseen = 0;
                this.search = None;
                this.lines = Lines::default();
                this.open(cx);
            }
        })
        .detach();
        let mut this = Self {
            visible: false,
            unseen: 0,
            session,
            lines: Lines::default(),
            filter,
            follow: true,
            scroll: UniformListScrollHandle::new(),
            stream: None,
            search: None,
            error: None,
        };
        this.open(cx);
        this
    }

    fn search(&mut self, filter: String, cx: &mut Context<Self>) {
        let first = self.lines.first;
        let keys: Vec<_> = self.lines.rows.iter().map(|(_, key)| key.clone()).collect();
        let scan = cx.background_executor().spawn(async move {
            let matches = keys.iter().enumerate().filter_map(|(i, key)| key.contains(&filter).then_some(first + i)).collect();
            (filter, matches, first + keys.len())
        });
        self.search = Some(cx.spawn(async move |this, cx| {
            let (filter, matches, end) = scan.await;
            let _ = this.update(cx, |this, cx| {
                this.lines.apply_filter(filter, matches, end);
                this.changed(cx);
            });
        }));
    }

    fn changed(&self, cx: &mut Context<Self>) {
        if self.follow && !self.lines.visible.is_empty() {
            self.scroll.scroll_to_item(self.lines.visible.len() - 1, ScrollStrategy::Bottom);
        }
        cx.notify();
    }

    fn retry(&mut self, error: tonic::Status, cx: &mut Context<Self>) {
        if error.code() != tonic::Code::DeadlineExceeded && self.error.as_deref() != Some(crate::client::reason(&error)) {
            self.error = Some(crate::client::reason(&error).into());
            cx.notify();
        }
        self.stream = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| this.open(cx));
        }));
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.session.read(cx).client.clone() else {
            return;
        };
        self.stream = Some(client::unary(cx, snapshot(host.clone()), move |this, result, cx| {
            let (lines, at) = match result {
                Ok(pair) => pair,
                Err(e) => return this.retry(e, cx),
            };
            this.search = None;
            this.lines = lines;
            let filter = this.filter.read(cx).value();
            if !filter.is_empty() {
                this.search(filter.to_lowercase(), cx);
            }
            this.error = None;
            this.changed(cx);
            this.stream = Some(client::follow(
                cx,
                async move {
                    let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
                    host.client()
                        .status
                        .trace_events
                        .watch_with(BYTES, EVENTS, StatusTraceEventsWatchOptions { at: Some(at), context })
                        .await
                },
                |this, result, cx| match result {
                    Ok(None) => this.retry(tonic::Status::unavailable("Console disconnected. Reconnecting…"), cx),
                    Ok(Some(batch)) if batch.events.is_empty() => {}
                    Ok(Some(batch)) => {
                        if !this.visible {
                            this.unseen += batch.events.len();
                        }
                        this.lines.append(batch.events);
                        this.changed(cx);
                    }
                    Err(error) => this.retry(error, cx),
                },
            ));
        }));
    }
}

impl Render for Console {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.lines.visible.len();
        let height = control_height(cx);
        v_flex()
            .size_full()
            .border_t_1()
            .border_color(cx.theme().border)
            .gap_1()
            .px_3()
            .py_2()
            .child(
                h_flex()
                    .gap_2()
                    .child("Console")
                    .child(div().flex_1().min_w_0().child(Input::new(&self.filter).small().min_h(height)))
                    .child(
                        div().text_xs().min_w_0().max_w(rems(10.)).truncate().text_color(cx.theme().muted_foreground).child(
                            self.error.clone().unwrap_or_else(|| if count == 1 { "1 Line".into() } else { format!("{count} Lines") }),
                        ),
                    )
                    .child(Button::new("follow").small().min_h(height).label("Follow").selected(self.follow).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.follow = !this.follow;
                            this.changed(cx);
                        },
                    )))
                    .child(Button::new("clear").small().min_h(height).ghost().label("Clear").on_click(cx.listener(|this, _, _, cx| {
                        this.search = None;
                        this.lines.filter = this.filter.read(cx).value().to_lowercase();
                        this.lines.rows.clear();
                        this.lines.visible.clear();
                        cx.notify();
                    }))),
            )
            .child(
                uniform_list(
                    "log",
                    count,
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|i| {
                                // Log lines are read, not tapped, so they stay dense at any density.
                                div()
                                    .h(rems(1.25))
                                    .line_height(rems(1.25))
                                    .text_xs()
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .truncate()
                                    .child(this.lines.rows[this.lines.visible[i] - this.lines.first].0.clone())
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .flex_1()
                .min_h_0(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{LIMIT, Lines, VecDeque};
    #[test]
    fn rolling_filter_survives_eviction_and_refiltering() {
        let mut lines = Lines::default();
        lines.apply_filter("warn".into(), VecDeque::new(), 0);
        lines.push("WARN".into());
        for _ in 0..LIMIT {
            lines.push("info".into());
        }
        assert!(lines.visible.is_empty());
        lines.push("Warning".into());
        lines.apply_filter(String::new(), (0..LIMIT).collect(), LIMIT);
        assert_eq!(lines.visible.len(), LIMIT);
        assert_eq!(lines.rows[lines.visible[LIMIT - 1] - lines.first].0, "Warning");
    }
}
