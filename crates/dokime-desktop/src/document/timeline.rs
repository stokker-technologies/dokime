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
    components::metric,
    connection::host,
    state::{Change, Session},
};
use dokime_client_internal as api;
use dokime_presentation::{format, records};
use gpui_kit::{
    base::TestTextExt,
    component::{Sizable, WindowExt, button::Button, h_flex, v_flex},
    *,
};
use std::{collections::VecDeque, sync::Arc};
use tonic::Status;

struct Entry {
    at: String,
    level: &'static str,
    message: String,
    fields: Vec<(String, String)>,
}

async fn follow(host: host::Session, id: String, tx: tokio::sync::mpsc::Sender<Vec<Arc<Entry>>>) -> Result<(), Status> {
    let client = host.client();
    let schema = client
        .executions
        .schemas
        .get_with(
            &id,
            api::ExecutionsSchemasGetOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await;
    let schemas = records::Schemas::new(&schema.into_iter().collect::<Vec<_>>()).ok();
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
                let at =
                    record.timestamp.as_ref().map(|t| format::timestamp(t, None, None, None, local_offset(t.seconds))).unwrap_or_default();
                let mut fields: Vec<_> = schemas
                    .as_ref()
                    .and_then(|s| s.decode(record).ok())
                    .map(|m| {
                        records::fields(&m)
                            .into_iter()
                            .filter(|(key, _)| !key.ends_with("_id"))
                            .map(|(name, value)| (format::title(&name), value.to_string()))
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(detail) = &record.details {
                    fields.push(("Details".into(), format::value(detail, None)));
                }
                Arc::new(Entry {
                    at,
                    level: records::level(record),
                    message: records::message(record).to_owned(),
                    fields,
                })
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
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let worker = client::unary(cx, follow(host, id, tx), |this, result, cx| {
            this.error = result.err().map(|e| e.message().to_owned());
            cx.notify();
        });
        let feed = cx.spawn(async move |weak, cx| {
            while let Some(batch) = rx.recv().await {
                if weak
                    .update(cx, |this, cx| {
                        this.entries.extend(batch);
                        let drop_count = this.entries.len().saturating_sub(2000);
                        this.entries.drain(..drop_count);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.watch = Some((worker, feed));
    }
}

impl Render for Timeline {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        if self.entries.is_empty() {
            return div().child(self.error.clone().unwrap_or_else(|| "No Records".into()));
        }
        div().children(self.error.clone()).child(
            uniform_list("timeline", self.entries.len(), move |range, _, cx| {
                let Some(entity) = weak.upgrade() else { return Vec::new() };
                let entries = &entity.read(cx).entries;
                range
                    .map(|i| {
                        let entry = entries[entries.len() - 1 - i].clone();
                        h_flex()
                            .h(px(36.))
                            .gap_3()
                            .child(entry.at.clone())
                            .child(entry.level)
                            .child(div().flex_1().truncate().child(entry.message.clone()).test_text(entry.message.clone()))
                            .child(Button::new(("record", i)).small().label("Details").on_click(move |_, window, cx| {
                                let entry = entry.clone();
                                window.open_dialog(cx, move |dialog, _, cx| {
                                    dialog.centered().title("Record Details").child(
                                        v_flex()
                                            .id("fields")
                                            .max_h(px(420.))
                                            .overflow_y_scroll()
                                            .gap_2()
                                            .child(entry.at.clone())
                                            .child(entry.message.clone())
                                            .children(entry.fields.iter().map(|(name, value)| metric(name.clone(), value.clone(), cx))),
                                    )
                                });
                            }))
                    })
                    .collect::<Vec<_>>()
            })
            .h(px((self.entries.len().min(10) * 36) as f32)),
        )
    }
}
