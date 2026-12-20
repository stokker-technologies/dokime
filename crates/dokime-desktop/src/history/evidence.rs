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
use dokime_presentation::format;
use dokime_sdk::EvidenceScope;
use gpui_kit::*;
use harmos_protocol::model::ReadCut;
use tonic::Status;

pub(crate) struct Evidence {
    session: Entity<Session>,
    id: String,
    cut: Option<ReadCut>,
    schema: std::sync::Arc<api::TelemetrySchema>,
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    next: String,
    task: Option<Task<()>>,
    pub message: Option<String>,
}
pub(crate) fn open(
    session: &Entity<Session>, id: String, schema: std::sync::Arc<api::TelemetrySchema>, window: &mut Window, cx: &mut App,
) -> Entity<TableState<Evidence>> {
    let columns = std::iter::once("Time".into())
        .chain(schema.columns.iter().map(|f| f.metadata.as_ref().map_or_else(|| "Value".into(), |m| m.label.clone())))
        .collect();
    let table = cx.new(|cx| {
        TableState::new(
            Evidence {
                session: session.clone(),
                id,
                cut: None,
                schema,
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
        self.task = Some(client::unary(cx, read(host, self.id.clone(), self.schema.clone(), cut, page), |table, result, cx| {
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
        Column::new(i.to_string(), self.columns[i].clone()).width(px(150.))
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
    host: host::Session, id: String, schema: std::sync::Arc<api::TelemetrySchema>, cut: Option<ReadCut>, page: api::PageRequest,
) -> Result<(Vec<Vec<String>>, String, Option<ReadCut>), Status> {
    let at = cut.clone();
    let page = Some(page);
    let context = context(&host)?;
    let scope = EvidenceScope {
        execution_id: Some(id.clone()),
        ..Default::default()
    };
    let client = host.client();
    let reply = client
        .evidence
        .samples
        .list_with(scope, vec![schema.stream.clone()], api::EvidenceSamplesListOptions { at, page, context, ..Default::default() })
        .await?;
    let rows = reply
        .samples
        .iter()
        .map(|s| {
            let time = s
                .timestamp
                .as_ref()
                .map_or_else(String::new, |t| format::timestamp(t, None, None, None, crate::document::local_offset(t.seconds)));
            let mut row = vec![time];
            for field in &schema.columns {
                let value = field.metadata.as_ref().and_then(|m| s.values.as_ref()?.values.get(&m.identifier));
                row.push(value.map_or_else(|| "—".into(), |v| format::value(v, None)));
            }
            row
        })
        .collect();
    let (next, resolved) = (reply.next_page_token, reply.resolved_at);
    if cut.is_some() && resolved != cut || !next.is_empty() && resolved.is_none() {
        return Err(Status::failed_precondition("Checkpoint changed. Reopen the execution."));
    }
    Ok((rows, next, resolved))
}
