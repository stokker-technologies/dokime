// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod start;
use crate::{
    components::{Rows, TableColumn, empty_state, table_panel},
    route::Route,
    state::{Change, Projection, Session},
};
use component::{
    Disableable, Sizable,
    button::Button,
    input::{Input, InputEvent, InputState},
    table::{Column, TableState},
    v_flex,
};
use dokime_client_internal::{SuitesListOptions, SuitesListResponse};
use dokime_sdk::{Metadata, TestCaseTemplate};
use gpui_kit::*;
pub(crate) use start::new_cycle;
use std::rc::Rc;

pub(crate) fn context(host: &crate::connection::host::Session) -> Result<dokime_client_internal::CallOptions, tonic::Status> {
    host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))
}

#[derive(Clone)]
struct Template {
    suite: Metadata,
    template: TestCaseTemplate,
    tags: String,
    unavailable: bool,
    session: Entity<Session>,
}
impl Template {
    fn name(&self) -> String {
        self.template.metadata.as_ref().map_or_else(|| "Untitled".into(), |m| m.label.clone())
    }
}
pub struct Library {
    session: Entity<Session>,
    suites: Entity<Projection<SuitesListResponse>>,
    search: Entity<InputState>,
    table: Option<Entity<TableState<Rows<Rc<Template>>>>>,
}
impl Library {
    pub fn new(session: Entity<Session>, _: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let suites = Projection::load(
            &session,
            &[Change::Library],
            |host| async move { host.client().suites.list_with(SuitesListOptions { context: context(&host)?, at: None }).await },
            cx,
        );
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Suites, Templates and Tags"));
        cx.observe(&suites, |this, _, cx| {
            this.table = None;
            cx.notify()
        })
        .detach();
        cx.subscribe(&search, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.table = None;
                cx.notify()
            }
        })
        .detach();
        Self { session, suites, search, table: None }
    }
    fn rows(&self, window: &mut Window, cx: &mut App) -> Result<Entity<TableState<Rows<Rc<Template>>>>, String> {
        let data = self.suites.read(cx);
        if let Some(e) = &data.error {
            return Err(e.message().to_owned());
        }
        let data = data.value.as_ref().ok_or("Loading Suites…")?;
        let query = self.search.read(cx).value().to_lowercase();
        let mut rows = vec![];
        for suite in &data.values {
            let Some(meta) = &suite.metadata else { continue };
            for template in &suite.templates {
                let Some(info) = &template.metadata else { continue };
                let tags = suite.tags.iter().chain(&template.tags).cloned().collect::<Vec<_>>().join(" · ");
                let text = format!("{} {} {} {}", meta.label, info.label, info.description, tags).to_lowercase();
                if query.split_whitespace().all(|word| text.contains(word)) {
                    rows.push(Rc::new(Template {
                        suite: meta.clone(),
                        template: template.clone(),
                        tags,
                        unavailable: suite.unavailable,
                        session: self.session.clone(),
                    }))
                }
            }
        }
        if rows.is_empty() {
            return Err(if query.is_empty() { "No Suites" } else { "No Matching Templates" }.into());
        }
        let columns: Vec<TableColumn<Rc<Template>>> = vec![
            TableColumn {
                column: Column::new("template", "Template").width(px(260.)),
                compare: None,
                cell: |row, _, _| div().truncate().child(row.name()).into_any_element(),
            },
            TableColumn {
                column: Column::new("suite", "Suite").width(px(200.)),
                compare: None,
                cell: |row, _, _| div().truncate().child(row.suite.label.clone()).into_any_element(),
            },
            TableColumn {
                column: Column::new("tags", "Tags").width(px(200.)),
                compare: None,
                cell: |row, _, _| div().truncate().child(row.tags.clone()).into_any_element(),
            },
            TableColumn {
                column: Column::new("actions", "Actions").width(px(140.)),
                compare: None,
                cell: |row, _, _| {
                    let row = row.clone();
                    Button::new("configure")
                        .small()
                        .label(if row.unavailable { "Unavailable" } else { "Configure" })
                        .disabled(row.unavailable)
                        .on_click(move |_, window, cx| start::open(row.session.clone(), Some(row.clone()), window, cx))
                        .into_any_element()
                },
            },
        ];
        Ok(cx.new(|cx| TableState::new(Rows::new(columns, rows), window, cx)))
    }
}
impl Render for Library {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.table.clone().map(Ok).unwrap_or_else(|| self.rows(window, cx)) {
            Ok(table) => {
                self.table = Some(table.clone());
                table_panel(&table).into_any_element()
            }
            Err(message) => empty_state(message, "").into_any_element(),
        };
        v_flex().size_full().gap_3().child(Input::new(&self.search)).child(div().flex_1().min_h_0().child(body))
    }
}
