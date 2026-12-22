// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod details;

use super::{context, local_offset};
use crate::components::{Width, body_row, cell, frame, header_row};
use crate::{
    client,
    connection::host,
    state::{Change, Session},
};
use dokime_client_internal as api;
use dokime_presentation::{format, records};
use dokime_sdk::{EvidenceScope, Severity};
use gpui_kit::{
    base::TestTextExt,
    component::{
        ActiveTheme, Icon, IconName, Sizable,
        button::Button,
        h_flex,
        input::{Input, InputEvent, InputState},
        menu::DropdownMenu,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{
        Arc, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};
use tonic::Status;

const LEVEL: Width = Width::Rems(5.25);
const RECORD: Width = Width::Part(0.22);
/// The filter's levels, quietest first; hiding a level hides every quieter one too.
const LEVELS: [&str; 4] = ["Debug", "Info", "Warning", "Error"];

struct Entry {
    at: String,
    level: &'static str,
    title: String,
    summary: String,
    search: String,
    record: dokime_sdk::CapturedRecord,
    schemas: Option<Arc<records::Schemas>>,
    /// Its number among the records of its type in its execution, and how many arrived so far.
    number: usize,
    count: Arc<AtomicUsize>,
    /// The record of its type before it; weak, so a long history is not dropped recursively.
    previous: Weak<Entry>,
}

impl Entry {
    fn new(record: dokime_sdk::CapturedRecord, schemas: Option<Arc<records::Schemas>>, previous: Option<&Arc<Self>>) -> Arc<Self> {
        let mut entry = Self {
            at: String::new(),
            level: records::level(&record),
            title: String::new(),
            summary: String::new(),
            search: String::new(),
            record,
            schemas,
            number: previous.map_or(0, |p| p.number) + 1,
            count: previous.map(|p| p.count.clone()).unwrap_or_default(),
            previous: previous.map(Arc::downgrade).unwrap_or_default(),
        };
        entry.count.store(entry.number, Ordering::Relaxed);
        let offset = entry.offset();
        if let Some(t) = &entry.record.timestamp {
            entry.at = format!("{}.{:03}", format::timestamp(t, None, None, None, offset), t.nanos / 1_000_000);
        }
        let payload = entry.payload();
        let values = payload.as_ref().map(records::fields).unwrap_or_default();
        let shown = records::display(&entry.record, entry.schema(), values, offset);
        let mut search = format!("{} {}", shown.title, shown.message);
        for (name, value) in &shown.fields {
            search.push_str(&format!(" {name} {value}"));
        }
        entry.search = search.to_lowercase();
        entry.title = shown.title;
        entry.summary = shown.summary;
        Arc::new(entry)
    }

    /// The local time zone's offset when the record was taken.
    fn offset(&self) -> time::UtcOffset {
        local_offset(self.record.timestamp.as_ref().map_or(0, |t| t.seconds))
    }

    fn schema(&self) -> Option<&api::RecordSchema> {
        self.schemas.as_ref()?.schema(&self.record)
    }

    fn payload(&self) -> Option<records::DynamicMessage> {
        self.schemas.as_ref()?.decode(&self.record).ok()
    }

    fn execution(&self) -> Option<&String> {
        self.record.scope.as_ref()?.execution_id.as_ref()
    }
}

async fn schemas(host: host::Session, id: String) -> Result<(String, Option<Arc<records::Schemas>>), Status> {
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
    Ok((id, records::Schemas::new(&pages).ok().map(Arc::new)))
}

async fn follow(host: host::Session, scope: EvidenceScope, tx: tokio::sync::mpsc::Sender<Vec<Arc<Entry>>>) -> Result<(), Status> {
    let client = host.client();
    let mut contracts = HashMap::new();
    // The newest record of each type in each execution.
    let mut newest = HashMap::<_, Arc<Entry>>::new();
    let selection = dokime_sdk::CapturedRecordSelection { scope: Some(scope), ..Default::default() };
    let open = client.evidence.records.watch_with(
        "",
        api::EvidenceRecordsWatchOptions {
            selection: Some(selection),
            context: context(&host)?,
            ..Default::default()
        },
    );
    let mut watch = host::Watch::open(open).await?;
    while let Some(update) = watch.next().await? {
        if update.resync_required.is_some() {
            return Err(Status::aborted("Record History Changed"));
        }
        // Each run can have a different frozen schema for the same record type.
        let ids = update
            .records
            .iter()
            .filter_map(|r| r.scope.as_ref()?.execution_id.as_ref())
            .filter(|id| !contracts.contains_key(*id))
            .collect::<HashSet<_>>();
        let mut reads = tokio::task::JoinSet::new();
        for id in ids {
            reads.spawn(schemas(host.clone(), id.clone()));
        }
        while let Some(result) = reads.join_next().await {
            let (id, contract) = result.map_err(|_| Status::internal("Reload Records"))??;
            contracts.insert(id, contract);
        }
        let entries = update
            .records
            .into_iter()
            .map(|record| {
                let execution = record.scope.as_ref().and_then(|s| s.execution_id.clone());
                let schemas = execution.as_ref().and_then(|id| contracts.get(id)).cloned().flatten();
                let kind = (execution, record.record_type.clone());
                let entry = Entry::new(record, schemas, newest.get(&kind));
                newest.insert(kind, entry.clone());
                entry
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
    host: Option<host::Session>,
    error: Option<String>,
}

impl Timeline {
    pub(super) fn new(session: &Entity<Session>, scope: EvidenceScope, cx: &mut Context<Self>) -> Self {
        let mut timeline = Self::default();
        timeline.start(session, scope.clone(), cx);
        cx.subscribe(session, move |this, session, event: &Change, cx| {
            if *event == Change::Connection {
                this.start(&session, scope.clone(), cx)
            }
        })
        .detach();
        timeline
    }
    fn start(&mut self, session: &Entity<Session>, scope: EvidenceScope, cx: &mut Context<Self>) {
        *self = Self::default();
        let Some(host) = session.read(cx).client.clone() else { return };
        self.loading = true;
        self.host = Some(host.clone());
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let (owner, reopen) = (session.clone(), scope.clone());
        let worker = client::unary(cx, follow(host, scope, tx), move |this, result, cx| {
            if matches!(&result, Err(e) if e.code() == tonic::Code::DeadlineExceeded) {
                this.start(&owner, reopen.clone(), cx);
                return;
            }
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
            self.types.entry(entry.record.record_type.clone()).or_insert_with(|| (entry.title.clone(), 0)).1 += 1;
            if !self.pending && self.matches(&entry) {
                self.rows.push_front(entry.clone());
            }
            self.entries.push_front(entry);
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
    pub(super) fn sample(&mut self, range: std::ops::Range<u64>, cx: &mut Context<Self>) {
        let schemas = tests::schemas();
        for record in range.map(tests::reading) {
            let previous = self.entries.iter().find(|e| e.record.record_type == record.record_type);
            let entry = Entry::new(record, Some(schemas.clone()), previous);
            self.receive(vec![entry], cx);
        }
    }

    fn matches(&self, entry: &Entry) -> bool {
        (self.kind.is_empty() || self.kind == entry.record.record_type)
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
    let (color, icon) = match entry.record.severity() {
        Severity::Warning => (cx.theme().warning, Some(IconName::TriangleAlert)),
        Severity::Failure => (cx.theme().danger, Some(IconName::CircleAlert)),
        Severity::Info => (cx.theme().info, None),
        _ => (cx.theme().muted_foreground, None),
    };
    h_flex().gap_1().text_color(color).children(icon.map(|i| Icon::new(i).xsmall())).child(entry.level.to_uppercase())
}

impl Render for Timeline {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending && !self.dialog && self.scroll.0.borrow().base_handle.offset().y >= px(0.) {
            self.filter();
        }
        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .children(self.error.clone().map(|e| crate::components::notice_card(crate::components::Notice::Failed(e.into()), cx)));
        if self.entries.is_empty() {
            return body.when(self.error.is_none(), |el| {
                let notice =
                    if self.loading { crate::components::Notice::Loading } else { crate::components::Notice::Empty("No Records".into()) };
                el.child(crate::components::notice_card(notice, cx))
            });
        }
        body = body.child(self.controls(window, cx));
        if self.rows.is_empty() {
            return body.child(crate::components::notice_card(crate::components::Notice::Empty("No Matching Records".into()), cx));
        }
        let dates = self.dates;
        let time = Width::Rems(if dates { 12.5 } else { 6.75 });
        let header = header_row(cx)
            .child(cell(time).child("Time"))
            .child(cell(LEVEL).child("Level"))
            .child(cell(RECORD).child("Record"))
            .child(cell(Width::Rest).child("Summary"));
        let weak = cx.weak_entity();
        let list = uniform_list("timeline", self.rows.len(), move |range, _, cx| {
            let Some(entity) = weak.upgrade() else { return Vec::new() };
            let rows = &entity.read(cx).rows;
            range
                .map(|i| {
                    let entry = rows[i].clone();
                    let at = if dates { &entry.at } else { entry.at.split_once(' ').map_or("", |(_, s)| s) };
                    let summary = entry.summary.clone();
                    let weak = weak.clone();
                    body_row(cx)
                        .id(("record", i))
                        .h(crate::settings_page::row_height(cx))
                        .cursor_pointer()
                        .hover(|el| el.bg(cx.theme().table_hover))
                        .child(cell(time).font_family(cx.theme().mono_font_family.clone()).child(at.to_owned()))
                        .child(level(&entry, cx).w(rems(5.25)).flex_shrink_0())
                        .child(cell(RECORD).truncate().child(entry.title.clone()).test_text(entry.title.clone()))
                        .child(cell(Width::Rest).truncate().child(summary.clone()).test_text(summary))
                        .on_click(move |_, window, cx| details::open(i, entry.clone(), weak.clone(), window, cx))
                        .test_support()
                        .aria_label("Open Record Details")
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.scroll)
        .h(crate::settings_page::row_height(cx) * self.rows.len().min(12) as f32);
        body.child(frame(cx).child(header).child(list))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost_types::{DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet, field_descriptor_proto::Type};

    /// Two record types with a connected flag and a reading.
    pub(super) fn schemas() -> Arc<records::Schemas> {
        let field = |name: &str, number, kind: Type| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number),
            r#type: Some(kind as i32),
            ..Default::default()
        };
        let message = DescriptorProto {
            name: Some("Reading".into()),
            field: vec![field("connected", 1, Type::Bool), field("reading", 2, Type::Uint64)],
            ..Default::default()
        };
        let file = FileDescriptorProto {
            name: Some("reading.proto".into()),
            syntax: Some("proto3".into()),
            message_type: vec![message],
            ..Default::default()
        };
        let page = api::SchemasGetResponse {
            types: Some(FileDescriptorSet { file: vec![file] }),
            records: ["link_status", "power"]
                .map(|kind| api::RecordSchema {
                    record_type: kind.into(),
                    schema_version: 1,
                    message_name: "Reading".into(),
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        Arc::new(records::Schemas::new(&[page]).unwrap())
    }

    pub(super) fn reading(i: u64) -> dokime_sdk::CapturedRecord {
        use prost::encoding::encode_varint;
        let mut payload = vec![8, 1, 16];
        encode_varint(i, &mut payload);
        dokime_sdk::CapturedRecord {
            record_type: if i == 2001 { "power" } else { "link_status" }.into(),
            schema_version: 1,
            record_id: i.to_string(),
            sequence: i,
            timestamp: Some(prost_types::Timestamp {
                seconds: 1_797_000_000,
                nanos: 103_000_000,
            }),
            message: Some(format!("Reading {i}")),
            severity: match i {
                2001 => Severity::Failure,
                2000 => Severity::Warning,
                _ => Severity::Info,
            } as i32,
            payload,
            ..Default::default()
        }
    }
}
