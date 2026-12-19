// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{components::empty_state, state::Session};
use component::{
    ActiveTheme, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    notification::Notification,
    v_flex,
};
use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub enum Tone {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Notice {
    pub title: String,
    pub message: String,
    pub details: Option<String>,
    pub tone: Tone,
}

impl Notice {
    fn show(&self, window: &mut Window, cx: &mut App) {
        let notice = self.clone();
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog.centered().title(notice.title.clone()).child(
                v_flex()
                    .id("details")
                    .max_h(px(400.))
                    .h_full()
                    .gap_3()
                    .child(notice.message.clone())
                    .children(notice.details.clone().map(|text| crate::components::path_pill(text, cx))),
            )
        });
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    sequence: u64,
    unread: bool,
    notice: Notice,
    time: String,
}

pub struct Inbox {
    entries: VecDeque<Entry>,
    path: PathBuf,
}

impl Inbox {
    pub fn load(path: PathBuf) -> Self {
        let mut entries: VecDeque<Entry> =
            std::fs::read(&path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
        entries.truncate(250);
        Self { entries, path }
    }

    pub fn unread(&self) -> usize {
        self.entries.iter().filter(|entry| entry.unread).count()
    }

    fn save(&self, cx: &mut Context<Self>) {
        if let Ok(data) = serde_json::to_vec(&self.entries)
            && let Err(error) = std::fs::write(&self.path, data)
        {
            tracing::warn!(%error,"Save notifications");
        }
        cx.notify();
    }

    pub fn push(&mut self, notice: Notice, window: &mut Window, cx: &mut Context<Self>) {
        let toast = match notice.tone {
            Tone::Info => Notification::info,
            Tone::Success => Notification::success,
            Tone::Warning => Notification::warning,
            Tone::Error => Notification::error,
        };
        let details = notice.clone();
        window.push_notification(
            toast(notice.message.clone()).title(notice.title.clone()).on_click(move |_, window, cx| details.show(window, cx)),
            cx,
        );
        let sequence = self.entries.front().map_or(1, |entry| entry.sequence + 1);
        let now = time::OffsetDateTime::now_utc();
        let now = now.to_offset(crate::document::local_offset(now.unix_timestamp()));
        let time = format!("{} {:02}:{:02}:{:02}", now.date(), now.hour(), now.minute(), now.second());
        self.entries.push_front(Entry { sequence, notice, unread: true, time });
        self.entries.truncate(250);
        self.save(cx);
    }
}

pub struct Notifications {
    inbox: Entity<Inbox>,
}

impl Notifications {
    pub fn new(session: Entity<Session>, cx: &mut Context<Self>) -> Self {
        let inbox = session.read(cx).inbox.clone();
        cx.observe(&inbox, |_, _, cx| cx.notify()).detach();
        Self { inbox }
    }
}

impl Render for Notifications {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let inbox = self.inbox.clone();
        let entries = &self.inbox.read(cx).entries;
        if entries.is_empty() {
            return empty_state("No Notifications", "New messages will appear here.").into_any_element();
        }
        v_flex()
            .id("notifications")
            .flex_1()
            .min_h_0()
            .h_full()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("read").min_h(crate::settings_page::control_height(cx)).small().label("Mark All as Read").on_click(
                        move |_, _, cx| {
                            inbox.update(cx, |this, cx| {
                                for entry in &mut this.entries {
                                    entry.unread = false;
                                }
                                this.save(cx);
                            })
                        },
                    ))
                    .child(
                        Button::new("clear").min_h(crate::settings_page::control_height(cx)).small().ghost().label("Clear All").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.inbox.update(cx, |this, cx| {
                                    this.entries.clear();
                                    this.save(cx);
                                })
                            }),
                        ),
                    ),
            )
            .child(
                uniform_list(
                    "inbox",
                    entries.len(),
                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                        let entries = &this.inbox.read(cx).entries;
                        range
                            .filter_map(|index| entries.get(index))
                            .map(|entry| {
                                let sequence = entry.sequence;
                                let inbox = this.inbox.clone();
                                h_flex()
                                    .w_full()
                                    .border_1()
                                    .border_color(cx.theme().border)
                                    .gap_3()
                                    .p_3()
                                    .bg(cx.theme().group_box)
                                    .rounded_md()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .font_weight(if entry.unread { FontWeight::BOLD } else { FontWeight::NORMAL })
                                                    .truncate()
                                                    .child(entry.notice.title.clone()),
                                            )
                                            .child(div().text_sm().truncate().child(entry.notice.message.clone()))
                                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(entry.time.clone())),
                                    )
                                    .child(
                                        Button::new(("details", sequence))
                                            .min_h(crate::settings_page::control_height(cx))
                                            .small()
                                            .label("Details")
                                            .on_click(move |_, window, cx| {
                                                inbox.update(cx, |this, cx| {
                                                    if let Some(entry) = this.entries.iter_mut().find(|entry| entry.sequence == sequence) {
                                                        entry.unread = false;
                                                        entry.notice.show(window, cx);
                                                        this.save(cx);
                                                    }
                                                })
                                            }),
                                    )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .into_any_element()
    }
}
