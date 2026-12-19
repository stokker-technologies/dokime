// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{context, local_offset};
use crate::{
    client,
    connection::host,
    state::{Change, Session},
};
use dokime_client_internal as api;
use dokime_presentation::{format, records};
use gpui_kit::{
    base::{SelectableText, TestTextExt},
    component::{
        ActiveTheme, Icon, IconName, Sizable, WindowExt,
        button::Button,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::DropdownMenu,
        tooltip::Tooltip,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use tonic::Status;

const LIMIT: usize = 2000;
const LEVELS: [&str; 4] = ["Debug", "Info", "Warning", "Error"];

struct Entry {
    at: String,
    level: &'static str,
    kind: String,
    search: String,
    record: records::DisplayRecord,
}

impl Entry {
    fn new(at: String, level: &'static str, kind: String, record: records::DisplayRecord) -> Arc<Self> {
        let mut search = format!("{} {}", record.title, record.message);
        for (name, value) in &record.fields {
            search.push_str(&format!(" {name} {value}"));
        }
        Arc::new(Self {
            at,
            level,
            kind,
            search: search.to_lowercase(),
            record,
        })
    }
}

async fn follow(host: host::Session, id: String, tx: tokio::sync::mpsc::Sender<Vec<Arc<Entry>>>) -> Result<(), Status> {
    let client = host.client();
    let mut pages = Vec::new();
    let mut options = api::ExecutionsSchemasGetOptions {
        context: context(&host)?,
        ..Default::default()
    };
    while let Ok(page) = client.executions.schemas.get_with(&id, options).await {
        let token = page.next_page_token.clone();
        let at = page.resolved_at.clone();
        pages.push(page);
        if token.is_empty() {
            break;
        }
        options = api::ExecutionsSchemasGetOptions {
            context: context(&host)?,
            at,
            page: Some(api::PageRequest { page_token: token, ..Default::default() }),
        };
    }
    let schemas = records::Schemas::new(&pages).ok();
    let selection = dokime_sdk::CapturedRecordSelection {
        scope: Some(dokime_sdk::EvidenceScope {
            execution_id: Some(id),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut watch = client
        .evidence
        .records
        .watch_with(
            "",
            api::EvidenceRecordsWatchOptions {
                selection: Some(selection),
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    while let Some(update) = watch.next().await? {
        if update.resync_required.is_some() {
            return Err(Status::aborted("Record History Changed"));
        }
        let entries = update
            .records
            .iter()
            .map(|record| {
                let at = record
                    .timestamp
                    .as_ref()
                    .map(|t| {
                        let time = format::timestamp(t, None, None, None, local_offset(t.seconds));
                        format!("{time}.{:03}", t.nanos / 1_000_000)
                    })
                    .unwrap_or_default();
                let schema = pages
                    .iter()
                    .flat_map(|p| &p.records)
                    .find(|s| s.record_type == record.record_type && s.schema_version == record.schema_version);
                let decoded = schemas.as_ref().and_then(|s| s.decode(record).ok());
                let display = records::display(record, schema, decoded.as_ref().map(records::fields).unwrap_or_default());
                Entry::new(at, records::level(record), record.record_type.clone(), display)
            })
            .collect();
        if tx.send(entries).await.is_err() {
            break;
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Timeline {
    entries: VecDeque<Arc<Entry>>,
    rows: VecDeque<Arc<Entry>>,
    total: usize,
    first_day: Option<String>,
    dates: bool,
    types: BTreeMap<String, (String, usize)>,
    search: Option<Entity<InputState>>,
    query: String,
    level: usize,
    kind: String,
    scroll: UniformListScrollHandle,
    pending: bool,
    dialog: bool,
    loading: bool,
    watch: Option<(Task<()>, Task<()>)>,
    error: Option<String>,
}

impl Timeline {
    pub(super) fn new(session: &Entity<Session>, id: String, cx: &mut Context<Self>) -> Self {
        let mut timeline = Self::default();
        timeline.start(session, id.clone(), cx);
        cx.subscribe(session, move |this, session, event: &Change, cx| {
            if *event == Change::Connection {
                this.start(&session, id.clone(), cx)
            }
        })
        .detach();
        timeline
    }
    fn start(&mut self, session: &Entity<Session>, id: String, cx: &mut Context<Self>) {
        *self = Self::default();
        let Some(host) = session.read(cx).client.clone() else { return };
        self.loading = true;
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let worker = client::unary(cx, follow(host, id, tx), |this, result, cx| {
            this.loading = false;
            this.error = result.err().map(|_| "Records Unavailable".into());
            cx.notify();
        });
        let feed = cx.spawn(async move |weak, cx| {
            while let Some(batch) = rx.recv().await {
                if weak
                    .update(cx, |this, cx| {
                        this.receive(batch, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.watch = Some((worker, feed));
    }

    fn receive(&mut self, batch: Vec<Arc<Entry>>, cx: &mut Context<Self>) {
        self.loading = false;
        self.total += batch.len();
        // Hold the visible rows until the reader returns to the live edge.
        self.pending |= self.dialog || self.scroll.0.borrow().base_handle.offset().y < px(0.);
        for entry in batch {
            if let Some((day, _)) = entry.at.split_once(' ') {
                self.dates |= self.first_day.get_or_insert_with(|| day.to_owned()) != day;
            }
            self.types.entry(entry.kind.clone()).or_insert_with(|| (entry.record.title.clone(), 0)).1 += 1;
            if !self.pending && self.matches(&entry) {
                self.rows.push_front(entry.clone());
            }
            self.entries.push_front(entry);
            if self.entries.len() > LIMIT {
                let old = self.entries.pop_back().unwrap();
                if !self.pending && self.rows.back().is_some_and(|row| Arc::ptr_eq(row, &old)) {
                    self.rows.pop_back();
                }
                let (_, count) = self.types.get_mut(&old.kind).unwrap();
                *count -= 1;
                if *count == 0 {
                    self.types.remove(&old.kind);
                    if self.kind == old.kind {
                        self.kind.clear();
                        self.pending = true;
                    }
                }
            }
        }
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn sample_status(&mut self, loading: bool, error: Option<&str>, cx: &mut Context<Self>) {
        self.loading = loading;
        self.error = error.map(str::to_owned);
        cx.notify();
    }

    #[cfg(test)]
    pub(super) fn sample(&mut self, range: std::ops::Range<usize>, cx: &mut Context<Self>) {
        self.receive(
            range
                .map(|i| {
                    let message = format!("Reading {i}");
                    Entry::new(
                        "2026-12-19 20:42:52.103".into(),
                        if i == LIMIT + 1 {
                            "Error"
                        } else if i == LIMIT {
                            "Warning"
                        } else {
                            "Info"
                        },
                        if i == LIMIT + 1 { "power" } else { "link" }.into(),
                        records::DisplayRecord {
                            title: if i == LIMIT + 1 { "Power" } else { "Link Status" }.into(),
                            summary: message.clone(),
                            message,
                            fields: vec![("Connected".into(), "Yes".into())],
                        },
                    )
                })
                .collect(),
            cx,
        );
    }

    fn matches(&self, entry: &Entry) -> bool {
        (self.kind.is_empty() || self.kind == entry.kind)
            && !LEVELS[..self.level].contains(&entry.level)
            && (self.query.is_empty() || matches_query(&entry.search, &self.query))
    }

    fn filter(&mut self) {
        self.rows = self.entries.iter().filter(|entry| self.matches(entry)).cloned().collect();
        self.pending = false;
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.scroll.0.borrow().base_handle.set_offset(point(px(0.), px(0.)));
        self.filter();
        cx.notify();
    }

    fn controls(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let search = self.search.get_or_insert_with(|| {
            let hint = if window.viewport_size().width < px(540.) { "Search" } else { "Search Records" };
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.query = input.read(cx).value().trim().to_lowercase();
                    this.reset(cx);
                }
            })
            .detach();
            input
        });
        let weak = cx.weak_entity();
        let level = self.level;
        let levels = Button::new("record-level")
            .min_h(crate::settings_page::control_height(cx))
            .small()
            .outline()
            .dropdown_caret(true)
            .label(if level == 0 { "All Levels" } else { LEVELS[level] })
            .dropdown_menu(move |mut menu, _, _| {
                for (i, name) in LEVELS.iter().enumerate() {
                    let weak = weak.clone();
                    menu = menu.item(crate::components::menu_item(if i == 0 { "All Levels" } else { *name }).checked(i == level).on_click(
                        move |_, _, cx| {
                            _ = weak.update(cx, |this, cx| {
                                this.level = i;
                                this.reset(cx)
                            });
                        },
                    ));
                }
                menu
            });
        let weak = cx.weak_entity();
        let label = self.types.get(&self.kind).map_or("All Records", |(label, _)| label).to_owned();
        let types = Button::new("record-type")
            .min_h(crate::settings_page::control_height(cx))
            .small()
            .outline()
            .dropdown_caret(true)
            .label(label)
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(entity) = weak.upgrade() else { return menu };
                let this = entity.read(cx);
                let mut options = vec![("All Records".to_owned(), String::new())];
                options.extend(this.types.iter().map(|(key, (label, _))| (label.clone(), key.clone())));
                options[1..].sort();
                for (label, key) in options {
                    let weak = weak.clone();
                    menu = menu.item(crate::components::menu_item(label).checked(key == this.kind).on_click(move |_, _, cx| {
                        _ = weak.update(cx, |this, cx| {
                            this.kind = key.clone();
                            this.reset(cx)
                        });
                    }));
                }
                menu
            });
        let n = self.rows.len();
        let count = if n == self.total { format!("{n} Records") } else { format!("{n} of {} Records", self.total) };
        h_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(search).min_h(crate::settings_page::control_height(cx)).id("record-search").small().cleanable(true)),
            )
            .child(levels)
            .child(types)
            .child(div().text_xs().text_color(cx.theme().muted_foreground).whitespace_nowrap().child(count.clone()).test_text(count))
    }
}

fn matches_query(mut text: &str, query: &str) -> bool {
    for part in query.split('*') {
        if part.contains('?') {
            let Some(end) = text.char_indices().find_map(|(i, _)| {
                let mut chars = text[i..].chars();
                part.chars().all(|p| chars.next().is_some_and(|c| p == '?' || c == p)).then_some(chars.as_str())
            }) else {
                return false;
            };
            text = end;
        } else if let Some((_, tail)) = text.split_once(part) {
            text = tail;
        } else {
            return false;
        }
    }
    true
}

fn level(entry: &Entry, cx: &App) -> Div {
    let (color, icon) = match entry.level {
        "Warning" => (cx.theme().warning, Some(IconName::TriangleAlert)),
        "Error" => (cx.theme().danger, Some(IconName::CircleAlert)),
        _ => (cx.theme().muted_foreground, None),
    };
    h_flex().gap_1().text_color(color).children(icon.map(|i| Icon::new(i).xsmall())).child(entry.level)
}

fn details(entry: Arc<Entry>, weak: WeakEntity<Timeline>, window: &mut Window, cx: &mut App) {
    _ = weak.update(cx, |this, _| this.dialog = true);
    window.open_dialog(cx, move |dialog, _, cx| {
        let weak = weak.clone();
        let record = &entry.record;
        dialog
            .centered()
            .title(record.title.clone())
            .on_close(move |_, _, cx| {
                _ = weak.update(cx, |this, cx| {
                    this.dialog = false;
                    cx.notify()
                });
            })
            .child(
                v_flex()
                    .id("record-fields")
                    .max_h(px(420.))
                    .overflow_y_scroll()
                    .gap_2()
                    .text_sm()
                    .child(h_flex().gap_3().child(entry.at.clone()).child(level(&entry, cx)))
                    .when(!record.message.is_empty(), |el| el.child(SelectableText::new("record-message", record.message.clone())))
                    .children(record.fields.iter().enumerate().map(|(i, (name, value))| {
                        h_flex()
                            .w_full()
                            .items_start()
                            .gap_3()
                            .child(div().w(relative(0.34)).text_color(cx.theme().muted_foreground).child(name.clone()))
                            .child(
                                div().flex_1().min_w_0().child(SelectableText::new(("value", i), value.clone()).test_text(value.clone())),
                            )
                    }))
                    .test_support(),
            )
    });
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending && !self.dialog && self.scroll.0.borrow().base_handle.offset().y >= px(0.) {
            self.filter();
        }
        let mut body = v_flex().w_full().min_w_0().gap_2().children(self.error.clone().map(|e| e.clone().test_text(e)));
        if self.entries.is_empty() {
            return body.when(self.error.is_none(), |el| {
                let status = if self.loading { "Loading Records" } else { "No Records" };
                el.child(status.test_text(status))
            });
        }
        body = body.child(self.controls(window, cx));
        if self.rows.is_empty() {
            return body.child("No Matching Records".test_text("No Matching Records"));
        }
        let dates = self.dates;
        let time_width = px(if dates { 174. } else { 94. });
        let height = crate::settings_page::row_height(cx);
        let row = move || h_flex().w_full().h(height).gap_2().px_2().text_xs().whitespace_nowrap();
        let header = row()
            .bg(cx.theme().muted)
            .text_color(cx.theme().muted_foreground)
            .child(div().w(time_width).flex_shrink_0().child("Time"))
            .child(div().w(px(78.)).flex_shrink_0().child("Level"))
            .child(div().w(relative(0.22)).child("Record"))
            .child("Summary");
        let weak = cx.weak_entity();
        let list = uniform_list("timeline", self.rows.len(), move |range, _, cx| {
            let Some(entity) = weak.upgrade() else { return Vec::new() };
            let rows = &entity.read(cx).rows;
            range
                .map(|i| {
                    let entry = rows[i].clone();
                    let at = if dates { &entry.at } else { entry.at.split_once(' ').map_or("", |(_, s)| s) };
                    let summary = entry.record.summary.clone();
                    let weak = weak.clone();
                    row()
                        .id(("record", i))
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .hover(|el| el.bg(cx.theme().accent))
                        .child(div().w(time_width).flex_shrink_0().font_family(cx.theme().mono_font_family.clone()).child(at.to_owned()))
                        .child(level(&entry, cx).w(px(78.)).flex_shrink_0())
                        .child(div().w(relative(0.22)).truncate().child(entry.record.title.clone()).test_text(entry.record.title.clone()))
                        .child(div().flex_1().min_w_0().truncate().child(summary.clone()).test_text(summary.clone()))
                        .tooltip(move |window, cx| Tooltip::new(summary.clone()).build(window, cx))
                        .on_click(move |_, window, cx| details(entry.clone(), weak.clone(), window, cx))
                        .test_support()
                        .aria_label("Open Record Details")
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .h(height * self.rows.len().min(12) as f32);
        body.child(
            v_flex()
                .w_full()
                .border_1()
                .border_color(cx.theme().border)
                .rounded(cx.theme().radius)
                .overflow_hidden()
                .child(header)
                .child(list),
        )
    }
}
