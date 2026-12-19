// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{client, connection::host, library::context, state::Session};
use component::table::{Column, TableDelegate, TableState};
use dokime_client_internal as api;
use dokime_presentation::{format, records};
use dokime_sdk::{ArtifactScope, CapturedRecordSelection, EvidenceScope};
use gpui_kit::*;
use harmos_protocol::model::ReadCut;
use tonic::Status;

#[derive(Clone)]
pub(crate) enum Kind {
    Records(std::sync::Arc<tokio::sync::OnceCell<records::Schemas>>),
    Files,
    Samples(Box<api::TelemetrySchema>),
}
pub(crate) struct Evidence {
    session: Entity<Session>,
    id: String,
    cut: Option<ReadCut>,
    kind: Kind,
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    next: String,
    task: Option<Task<()>>,
    pub message: Option<String>,
}
pub(crate) fn open(session: &Entity<Session>, id: String, kind: Kind, window: &mut Window, cx: &mut App) -> Entity<TableState<Evidence>> {
    let columns = match &kind {
        Kind::Records(_) => vec!["Sequence".into(), "Level".into(), "Message".into(), "Fields".into()],
        Kind::Files => vec!["File".into(), "Size [B]".into(), "Content Type".into()],
        Kind::Samples(schema) => std::iter::once("Sequence".into())
            .chain(schema.columns.iter().map(|f| f.metadata.as_ref().map_or_else(|| "Value".into(), |m| m.label.clone())))
            .collect(),
    };
    let table = cx.new(|cx| {
        TableState::new(
            Evidence {
                session: session.clone(),
                id,
                cut: None,
                kind,
                columns,
                rows: vec![],
                next: String::new(),
                task: None,
                message: None,
            },
            window,
            cx,
        )
    });
    table.update(cx, |t, cx| t.delegate_mut().fetch(cx));
    table
}
impl Evidence {
    fn fetch(&mut self, cx: &mut Context<TableState<Self>>) {
        let Some(host) = self.session.read(cx).client.clone() else { return };
        self.message = Some("Loading…".into());
        let cut = self.cut.clone();
        let page = api::PageRequest {
            page_token: self.next.clone(),
            page_size: 128,
            max_bytes: 4194304,
        };
        self.task = Some(client::unary(cx, read(host, self.id.clone(), self.kind.clone(), cut, page), |table, result, cx| {
            let d = table.delegate_mut();
            d.task = None;
            match result {
                Ok((_, next, _)) if !next.is_empty() && next == d.next => d.message = Some("Evidence page did not advance.".into()),
                Ok((rows, next, cut)) => {
                    d.cut = cut;
                    d.rows.extend(rows);
                    d.next = next;
                    d.message = d.rows.is_empty().then(|| "No Evidence".into())
                }
                Err(_) => d.message = Some("Evidence unavailable. Reopen the table to retry.".into()),
            }
            cx.notify()
        }))
    }
}
impl TableDelegate for Evidence {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        let width = match self.kind {
            Kind::Records(_) => [104., 96., 220., 250.][i],
            Kind::Files => [310., 110., 250.][i],
            Kind::Samples(_) => 150.,
        };
        Column::new(i.to_string(), self.columns[i].clone()).width(px(width))
    }
    fn has_more(&self, _: &App) -> bool {
        self.task.is_none() && self.message.is_none() && !self.next.is_empty()
    }
    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if self.has_more(cx) {
            self.fetch(cx)
        }
    }
    fn render_td(&mut self, r: usize, c: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        use gpui_kit::base::TestTextExt;
        let value = self.rows[r][c].clone();
        div()
            .id(("cell", c))
            .truncate()
            .child(value.clone())
            .test_text(value.clone())
            .tooltip(move |w, cx| component::tooltip::Tooltip::new(value.clone()).build(w, cx))
    }
}
async fn read(
    host: host::Session, id: String, kind: Kind, cut: Option<ReadCut>, page: api::PageRequest,
) -> Result<(Vec<Vec<String>>, String, Option<ReadCut>), Status> {
    let at = cut.clone();
    let page = Some(page);
    let context = context(&host)?;
    let scope = EvidenceScope {
        execution_id: Some(id.clone()),
        ..Default::default()
    };
    let client = host.client();
    let (rows, next, resolved) = match kind {
        Kind::Records(cache) => {
            let selection = Some(CapturedRecordSelection { scope: Some(scope), ..Default::default() });
            let schema = cache.get_or_try_init(|| schemas(&host, &id));
            let records = client.evidence.records.list_with(
                "",
                api::EvidenceRecordsListOptions {
                    selection,
                    at,
                    page,
                    context,
                    ..Default::default()
                },
            );
            let (reply, schema) = tokio::try_join!(records, schema)?;
            let rows = reply
                .records
                .iter()
                .map(|r| {
                    let fields = if r.message.is_some() || r.payload.is_empty() {
                        String::new()
                    } else {
                        schema
                            .decode(r)
                            .map(|m| {
                                records::fields(&m)
                                    .into_iter()
                                    .map(|(k, v)| format!("{} {v}", format::title(&k)))
                                    .collect::<Vec<_>>()
                                    .join(" · ")
                            })
                            .unwrap_or_else(|_| "Fields Unavailable".into())
                    };
                    vec![r.sequence.to_string(), records::level(r).into(), records::message(r).into(), fields]
                })
                .collect();
            (rows, reply.next_page_token, reply.resolved_at)
        }
        Kind::Files => {
            let scope = ArtifactScope {
                execution_id: Some(id),
                ..Default::default()
            };
            let reply = client.content.artifacts.list_with(scope, api::ContentArtifactsListOptions { at, page, context }).await?;
            let rows = reply
                .artifacts
                .into_iter()
                .map(|a| vec![a.filename, a.size_bytes.to_string(), a.content_type.unwrap_or_default()])
                .collect();
            (rows, reply.next_page_token, reply.resolved_at)
        }
        Kind::Samples(schema) => {
            let reply = client
                .evidence
                .samples
                .list_with(scope, vec![schema.stream], api::EvidenceSamplesListOptions { at, page, context, ..Default::default() })
                .await?;
            let rows = reply
                .samples
                .iter()
                .map(|s| {
                    let mut row = vec![s.sequence.to_string()];
                    for field in &schema.columns {
                        let value = field.metadata.as_ref().and_then(|m| s.values.as_ref()?.values.get(&m.identifier));
                        row.push(value.map_or_else(|| "—".into(), |v| format::value(v, None)));
                    }
                    row
                })
                .collect();
            (rows, reply.next_page_token, reply.resolved_at)
        }
    };
    if cut.is_some() && resolved != cut || !next.is_empty() && resolved.is_none() {
        return Err(Status::failed_precondition("Checkpoint changed. Reopen the execution."));
    }
    Ok((rows, next, resolved))
}

async fn schemas(host: &host::Session, id: &str) -> Result<records::Schemas, Status> {
    let mut pages = vec![];
    let mut token = String::new();
    let mut at = None;
    loop {
        let options = api::ExecutionsSchemasGetOptions {
            context: context(host)?,
            at,
            page: Some(api::PageRequest {
                page_token: token.clone(),
                page_size: 128,
                max_bytes: 4194304,
            }),
        };
        let reply = host.client().executions.schemas.get_with(id, options).await?;
        at = reply.resolved_at.clone();
        if !token.is_empty() && token == reply.next_page_token {
            return Err(Status::failed_precondition("Cannot read the checkpoint schema."));
        }
        token = reply.next_page_token.clone();
        pages.push(reply);
        if token.is_empty() {
            break;
        }
    }
    records::Schemas::new(&pages).map_err(Status::internal)
}
