// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    components::{Width, body_row, cell, dialog::Form, empty_state, frame, header_row},
    state::Session,
};
use component::scroll::ScrollableElement as _;
use component::{
    ActiveTheme, Icon, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    h_flex,
    notification::Notification,
    v_flex,
};
use gpui_kit::{assets::IconName, base::SelectableText, prelude::FluentBuilder, *};

const TONE: Width = Width::Rems(1.75);
const TITLE: Width = Width::Part(0.28);
const TIME: Width = Width::Rems(10.5);
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf, rc::Rc};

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
        Form {
            title: notice.title.clone().into(),
            body: Rc::new(move |_, cx| {
                v_flex()
                    .id("details")
                    .max_h(rems(28.))
                    .pr(crate::components::SCROLL_GUTTER)
                    .overflow_y_scrollbar()
                    .gap_3()
                    .child(SelectableText::new("notice-message", notice.message.clone()))
                    .children(notice.details.clone().map(|text| crate::components::path_pill(text, cx)))
                    .into_any_element()
            }),
            ..Default::default()
        }
        .open(window, cx);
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
    saving: Option<Task<()>>,
}

impl Inbox {
    pub fn load(path: PathBuf) -> Self {
        let mut entries: VecDeque<Entry> =
            std::fs::read(&path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
        entries.truncate(250);
        Self { entries, path, saving: None }
    }

    pub fn unread(&self) -> usize {
        self.entries.iter().filter(|entry| entry.unread).count()
    }

    /// Writes the inbox off the UI thread; each write waits for the one before it.
    fn save(&mut self, cx: &mut Context<Self>) {
        if let Ok(data) = serde_json::to_vec(&self.entries) {
            let (path, previous) = (self.path.clone(), self.saving.take());
            self.saving = Some(cx.background_spawn(async move {
                if let Some(previous) = previous {
                    previous.await;
                }
                if let Err(error) = std::fs::write(&path, data) {
                    tracing::warn!(%error, "Save notifications");
                }
            }));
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
            return empty_state("No Notifications", "New messages will appear here.", cx).into_any_element();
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
                frame(cx)
                    .flex_1()
                    .min_h_0()
                    .child(
                        header_row(cx)
                            .child(cell(TONE))
                            .child(cell(TITLE).child("Notification"))
                            .child(cell(Width::Rest).child("Message"))
                            .child(cell(TIME).child("Time")),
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
                                        let (icon, color) = match entry.notice.tone {
                                            Tone::Info => (IconName::Info, cx.theme().muted_foreground),
                                            Tone::Success => (IconName::CircleCheck, cx.theme().success),
                                            Tone::Warning => (IconName::TriangleAlert, cx.theme().warning),
                                            Tone::Error => (IconName::CircleAlert, cx.theme().danger),
                                        };
                                        body_row(cx)
                                            .id(("notice", sequence as usize))
                                            .h(crate::settings_page::row_height(cx))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(cx.theme().table_hover))
                                            .when(entry.unread, |row| row.font_weight(FontWeight::SEMIBOLD))
                                            .child(cell(TONE).child(Icon::new(icon).small().text_color(color)))
                                            .child(cell(TITLE).truncate().child(entry.notice.title.clone()))
                                            .child(cell(Width::Rest).truncate().child(entry.notice.message.clone()))
                                            .child(cell(TIME).font_family(cx.theme().mono_font_family.clone()).child(entry.time.clone()))
                                            .aria_label("Open Notification")
                                            .on_click(move |_, window, cx| {
                                                inbox.update(cx, |this, cx| {
                                                    if let Some(entry) = this.entries.iter_mut().find(|entry| entry.sequence == sequence) {
                                                        entry.unread = false;
                                                        entry.notice.show(window, cx);
                                                        this.save(cx);
                                                    }
                                                })
                                            })
                                    })
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .flex_1()
                        .min_h_0()
                        .w_full(),
                    ),
            )
            .into_any_element()
    }
}
