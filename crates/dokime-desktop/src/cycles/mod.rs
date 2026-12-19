// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    client,
    components::{empty_state, table_panel},
    library::{context, new_cycle},
    route::Route,
    state::{Change, Projection, Session},
};
use component::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    table::{Column, TableDelegate, TableState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_presentation::cycle;
use gpui_kit::*;
use harmos_protocol::model::ReadCut;
use tonic::Status;

pub struct Cycles {
    session: Entity<Session>,
    search: Entity<InputState>,
    table: Entity<TableState<Catalog>>,
    history: bool,
}
struct Catalog {
    waiting: Option<Entity<Projection<std::collections::HashMap<String, usize>>>>,
    archived: bool,
    session: Entity<Session>,
    executions: bool,
    query: String,
    rows: Vec<Row>,
    next: String,
    cut: Option<ReadCut>,
    task: Option<Task<()>>,
    error: Option<String>,
    selected: Vec<String>,
}
struct Row {
    title: String,
    subtitle: String,
    status: String,
    progress: String,
    route: Route,
}
impl Cycles {
    pub fn new(session: Entity<Session>, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let history = route == Route::History;
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let waiting = (!history).then(|| {
            Projection::load(
                &session,
                &[Change::Runtime],
                |host| async move {
                    let mut counts = std::collections::HashMap::new();
                    for view in crate::cycle::prompts::load(host, None, true).await? {
                        if let Some(id) = view.prompt.and_then(|p| p.scope).and_then(|scope| scope.cycle_id) {
                            *counts.entry(id).or_insert(0usize) += 1;
                        }
                    }
                    Ok(counts)
                },
                cx,
            )
        });
        let table = cx.new(|cx| {
            if let Some(prompts) = &waiting {
                cx.observe(prompts, |_, _, cx| cx.notify()).detach()
            }
            TableState::new(
                Catalog {
                    waiting,
                    archived: false,
                    session: session.clone(),
                    executions: history,
                    query: String::new(),
                    rows: vec![],
                    next: String::new(),
                    cut: None,
                    task: None,
                    error: None,
                    selected: vec![],
                },
                window,
                cx,
            )
        });
        table.update(cx, |s, cx| s.delegate_mut().fetch(false, cx));
        cx.observe(&table, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.table.update(cx, |s, cx| {
                    let d = s.delegate_mut();
                    d.query = text;
                    d.reset(cx)
                })
            }
        })
        .detach();
        cx.subscribe(&session, |this, _, change: &Change, cx| {
            this.table.update(cx, |s, cx| {
                let d = s.delegate_mut();
                if *change == Change::Connection {
                    d.selected.clear();
                    d.reset(cx)
                } else if *change == Change::Runtime && !this.history && d.task.is_none() && d.rows.len() <= 100 {
                    d.fetch(false, cx)
                }
            })
        })
        .detach();
        Self { session, search, table, history }
    }
}
impl Render for Cycles {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = self.table.read(cx).delegate();
        let mut bar = h_flex().gap_2().child(div().flex_1().child(Input::new(&self.search)));
        if !d.executions {
            bar = bar.child(Button::new("archive").label(if d.archived { "Show Current" } else { "Show Archived" }).on_click(cx.listener(
                |this, _, _, cx| {
                    this.table.update(cx, |s, cx| {
                        let d = s.delegate_mut();
                        d.archived = !d.archived;
                        d.reset(cx)
                    })
                },
            )));
        }
        if self.history {
            bar = bar.child(Button::new("switch").label(if d.executions { "Show Cycles" } else { "Show Executions" }).on_click(
                cx.listener(|this, _, _, cx| {
                    this.table.update(cx, |s, cx| {
                        let d = s.delegate_mut();
                        d.executions = !d.executions;
                        d.reset(cx)
                    })
                }),
            ));
            if d.selected.len() >= 2 {
                let executions = d.selected.clone();
                bar = bar.child(Button::new("compare").primary().label(format!("Compare ({})", executions.len())).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.session.update(cx, |s, cx| s.navigate(Route::Comparison { executions: executions.clone() }, cx))
                    },
                )))
            }
        } else {
            bar = bar.child(
                Button::new("new")
                    .primary()
                    .label("New Cycle")
                    .on_click(cx.listener(|this, _, w, cx| new_cycle(this.session.clone(), w, cx))),
            )
        }
        let mut body = v_flex().size_full().gap_3().child(bar);
        if let Some(e) = &d.error {
            body = body.child(
                h_flex().gap_2().child(div().text_color(cx.theme().danger).child(e.clone())).child(
                    Button::new("retry")
                        .label("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.table.update(cx, |s, cx| s.delegate_mut().reset(cx)))),
                ),
            )
        }
        if d.rows.is_empty() {
            if d.error.is_none() {
                body = body.child(empty_state(
                    if d.task.is_some() {
                        "Loading…"
                    } else if d.executions {
                        "No Executions"
                    } else {
                        "No Cycles"
                    },
                    "",
                ))
            }
            body
        } else {
            body.child(div().flex_1().min_h_0().child(table_panel(&self.table)))
        }
    }
}
impl Catalog {
    fn reset(&mut self, cx: &mut Context<TableState<Self>>) {
        self.rows.clear();
        self.next.clear();
        self.cut = None;
        self.task = None;
        self.fetch(false, cx)
    }
    fn fetch(&mut self, more: bool, cx: &mut Context<TableState<Self>>) {
        self.error = None;
        cx.notify();
        let Some(host) = self.session.read(cx).client.clone() else {
            self.error = Some("Connect to a backend.".into());
            return;
        };
        let page = Some(api::PageRequest {
            page_size: 100,
            max_bytes: 4194304,
            page_token: if more { self.next.clone() } else { String::new() },
        });
        let at = if more { self.cut.clone() } else { None };
        let text = self.query.clone();
        let executions = self.executions;
        let archive = if self.archived { api::ArchiveScope::Archived } else { api::ArchiveScope::Unarchived };
        self.task = Some(client::unary(
            cx,
            async move {
                let context = context(&host)?;
                let client = host.client();
                if executions {
                    let result = client
                        .executions
                        .list_with(
                            "",
                            api::ExecutionSelection {
                                archive: Some(api::ArchiveScope::All as i32),
                                ..Default::default()
                            },
                            api::ExecutionFilter { text, ..Default::default() },
                            api::ExecutionOrder {
                                descending: true,
                                key: api::ExecutionOrderKey::StartedAt as i32,
                            },
                            api::ExecutionsListOptions { at, page, context },
                        )
                        .await?;
                    let rows = result
                        .executions
                        .into_iter()
                        .filter_map(|e| {
                            let id = e.summary.as_ref()?.execution_id.clone();
                            Some(Row {
                                title: e.admitted_template.as_ref().map_or_else(|| "Execution".into(), |m| m.label.clone()),
                                subtitle: e.admitted_suite.as_ref().map_or_else(String::new, |m| m.label.clone()),
                                status: cycle::execution_label(&e).into(),
                                progress: e.progress.map_or_else(String::new, |p| format!("{} / {}", p.completed, p.total)),
                                route: Route::Detail { execution: id },
                            })
                        })
                        .collect::<Vec<_>>();
                    Ok::<_, Status>((rows, result.next_page_token, result.resolved_at))
                } else {
                    let result = client
                        .cycles
                        .list_with(
                            Default::default(),
                            api::CycleFilter {
                                text,
                                archive: Some(archive as i32),
                                ..Default::default()
                            },
                            api::CycleOrder {
                                key: api::CycleOrderKey::UpdatedAt as i32,
                                descending: true,
                            },
                            api::CyclesListOptions { at, page, context },
                        )
                        .await?;
                    let rows = result
                        .cycles
                        .into_iter()
                        .map(|c| {
                            let done = sealed_cases(&c);
                            Row {
                                title: c.metadata.as_ref().map_or_else(|| "Untitled".into(), |m| m.label.clone()),
                                subtitle: cycle::cases(c.case_count),
                                status: if c.status() == api::CycleStatus::Paused { "Paused" } else { cycle::cycle_label(&c, false) }
                                    .into(),
                                progress: format!("{done} / {}", c.case_count),
                                route: Route::Cycle {
                                    cycle: c.cycle_id,
                                    case: None,
                                    execution: None,
                                    focus: false,
                                },
                            }
                        })
                        .collect();
                    Ok((rows, result.next_page_token, result.resolved_at))
                }
            },
            move |state, result, cx| {
                let d = state.delegate_mut();
                d.task = None;
                match result {
                    Ok((_, next, cut)) if cut.is_none() || more && (cut != d.cut || next == d.next) => {
                        d.error = Some("The result set changed. Retry the search.".into())
                    }
                    Ok((rows, next, cut)) => {
                        if !more {
                            d.rows.clear()
                        }
                        d.rows.extend(rows);
                        d.next = next;
                        d.cut = cut
                    }
                    Err(e) => d.error = Some(e.message().to_owned()),
                }
                cx.notify()
            },
        ))
    }
}
impl TableDelegate for Catalog {
    fn columns_count(&self, _: &App) -> usize {
        5
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        let (name, width) = [("Name", 230.), ("Details", 160.), ("Status", 165.), ("Progress", 100.), ("Actions", 185.)][i];
        Column::new(name, name).width(px(width))
    }
    fn has_more(&self, _: &App) -> bool {
        self.task.is_none() && self.error.is_none() && !self.next.is_empty()
    }
    fn load_more(&mut self, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        if self.has_more(cx) {
            self.fetch(true, cx)
        }
    }
    fn render_td(&mut self, index: usize, col: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let row = &self.rows[index];
        if col == 2
            && let Route::Cycle { cycle, .. } = &row.route
            && let Some(count) = self.waiting.as_ref().and_then(|w| w.read(cx).value.as_ref()?.get(cycle))
        {
            return div().child(format!("Waiting ({count})")).into_any_element();
        }
        if col < 4 {
            return div().truncate().child([&row.title, &row.subtitle, &row.status, &row.progress][col].clone()).into_any_element();
        }
        let route = row.route.clone();
        let session = self.session.clone();
        let mut actions = h_flex().gap_1().flex_nowrap().child(
            Button::new("open").small().label("Open").on_click(move |_, _, cx| session.update(cx, |s, cx| s.navigate(route.clone(), cx))),
        );
        if let Route::Detail { execution } = &row.route {
            let id = execution.clone();
            actions =
                actions.child(Button::new("select").small().label(if self.selected.contains(&id) { "Remove" } else { "Select" }).on_click(
                    cx.listener(move |state, _, _, cx| {
                        let selected = &mut state.delegate_mut().selected;
                        if selected.contains(&id) {
                            selected.retain(|i| i != &id)
                        } else {
                            selected.push(id.clone())
                        }
                        cx.notify()
                    }),
                ))
        }
        if self.archived
            && let Route::Cycle { cycle, .. } = &row.route
        {
            let id = cycle.clone();
            actions = actions.child(Button::new("restore").small().label("Unarchive").on_click(cx.listener(move |state, _, _, cx| {
                let d = state.delegate_mut();
                let Some(host) = d.session.read(cx).client.clone() else { return };
                let id = id.clone();
                client::unary(
                    cx,
                    async move {
                        let cycles = &host.client().cycles;
                        let current = cycles.get_with(id.clone(), api::CyclesGetOptions { context: context(&host)?, at: None }).await?;
                        let mut value = current.value.ok_or_else(|| Status::not_found("Cycle unavailable."))?;
                        value.archived = false;
                        cycles
                            .set_with(
                                id,
                                value,
                                current.revision,
                                api::CyclesSetOptions {
                                    context: context(&host)?,
                                    ..Default::default()
                                },
                            )
                            .await
                    },
                    |state, result, cx| {
                        let d = state.delegate_mut();
                        match result {
                            Ok(_) => d.reset(cx),
                            Err(e) => {
                                d.error = Some(e.message().into());
                                cx.notify()
                            }
                        }
                    },
                )
                .detach()
            })));
        }
        actions.into_any_element()
    }
}

fn sealed_cases(c: &api::CycleSummary) -> u64 {
    c.result.as_ref().map_or(0, |r| {
        [r.passed, r.failed, r.blocked, r.not_evaluated, r.declared, r.skipped].into_iter().map(u64::from).sum::<u64>().min(c.case_count)
    })
}

pub(crate) struct Picker {
    cycles: Entity<Projection<Vec<api::CycleSummary>>>,
    search: Entity<InputState>,
    selected: Option<String>,
}

impl Picker {
    pub(crate) fn new(session: &Entity<Session>, selected: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Open Cycles"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify()).detach();
        let cycles = Projection::load(
            session,
            &[Change::Runtime],
            |host| async move {
                let mut options = api::CyclesListOptions {
                    context: context(&host)?,
                    at: None,
                    page: Some(api::PageRequest { page_size: 256, ..Default::default() }),
                };
                let mut rows = vec![];
                loop {
                    let result = host
                        .client()
                        .cycles
                        .list_with(
                            api::CycleSelection {
                                sealed: Some(false),
                                ..Default::default()
                            },
                            api::CycleFilter {
                                archive: Some(api::ArchiveScope::Unarchived as i32),
                                ..Default::default()
                            },
                            api::CycleOrder {
                                key: api::CycleOrderKey::UpdatedAt as i32,
                                descending: true,
                            },
                            options.clone(),
                        )
                        .await?;
                    rows.extend(result.cycles);
                    if result.next_page_token.is_empty() {
                        return Ok(rows);
                    }
                    options.at = result.resolved_at;
                    let page = options.page.as_mut().unwrap();
                    if page.page_token == result.next_page_token {
                        return Err(Status::data_loss("Cycle page repeated"));
                    }
                    page.page_token = result.next_page_token;
                }
            },
            cx,
        );
        cx.observe(&cycles, |this, cycles, cx| {
            let data = cycles.read(cx);
            if !data.loading()
                && let Some(rows) = &data.value
                && !rows.iter().any(|c| Some(&c.cycle_id) == this.selected.as_ref())
            {
                this.selected = (rows.len() == 1).then(|| rows[0].cycle_id.clone());
            }
            cx.notify()
        })
        .detach();
        Self { cycles, search, selected }
    }

    pub(crate) fn select(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.search.update(cx, |s, cx| s.set_value("", w, cx));
        cx.notify()
    }

    pub(crate) fn target<'a>(&self, cx: &'a App) -> Option<&'a api::CycleSummary> {
        let data = self.cycles.read(cx);
        if data.error.is_some() {
            return None;
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        data.value.as_ref()?.iter().find(|c| Some(&c.cycle_id) == self.selected.as_ref() && matches_cycle(c, &query))
    }
}
fn matches_cycle(c: &api::CycleSummary, query: &str) -> bool {
    query.is_empty()
        || c.metadata.as_ref().is_some_and(|m| m.label.to_lowercase().contains(query))
        || c.cycle_id.to_lowercase().contains(query)
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::{base::TestSupportExt, prelude::FluentBuilder};
        let data = self.cycles.read(cx);
        let body = v_flex().gap_2().text_sm();
        if let Some(error) = &data.error {
            return body.text_color(cx.theme().danger).child(error.message().to_owned());
        }
        let Some(rows) = &data.value else { return body.child("Loading Open Cycles…") };
        if rows.is_empty() {
            let empty = "Create a cycle to add these cases.";
            return body.child(div().id("empty-cycles").aria_label(empty).child(empty).test_support());
        }
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut list = v_flex().id("open-cycles").max_h(rems(12.)).overflow_y_scroll();
        let mut found = false;
        for c in rows {
            let name = c.metadata.as_ref().map_or("Untitled Cycle", |m| &m.label);
            if !matches_cycle(c, &query) {
                continue;
            }
            found = true;
            let id = c.cycle_id.clone();
            let selected = self.selected.as_ref() == Some(&id);
            list = list.child(
                h_flex()
                    .id(format!("pick-{id}"))
                    .aria_selected(selected)
                    .aria_label(name.to_owned())
                    .cursor_pointer()
                    .gap_3()
                    .px_2()
                    .h_9()
                    .flex_shrink_0()
                    .rounded(cx.theme().radius)
                    .hover(|s| s.bg(cx.theme().muted))
                    .when(selected, |row| row.bg(cx.theme().secondary).font_weight(FontWeight::SEMIBOLD))
                    .child(div().min_w_0().flex_1().truncate().child(name.to_owned()))
                    .child(if c.status() == api::CycleStatus::Paused { "Paused" } else { cycle::cycle_label(c, false) })
                    .child(cycle::cases(c.case_count))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(id.clone());
                        cx.notify()
                    }))
                    .test_support(),
            );
        }
        body.child(Input::new(&self.search)).child(list).when(!found, |body| body.child("No Matching Cycles"))
    }
}

#[cfg(test)]
mod tests {
    use super::{api, sealed_cases};
    #[test]
    fn progress_counts_sealed_cases_once_across_attempts() {
        let c = api::CycleSummary {
            case_count: 3,
            execution_count: 5,
            result: Some(api::ResultSummary {
                passed: 2,
                not_evaluated: 1,
                failed: 1,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(sealed_cases(&c), 3);
    }
}
