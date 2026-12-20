// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    connection::host,
    library::context,
    route::Route,
    state::{Change, Projection, Session},
};
use crate::{cycle::data::executions, shell::Shell};
use component::date_picker::{DatePickerEvent, DatePickerState};
use component::scroll::ScrollableElement as _;
use component::{
    ActiveTheme, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use dokime_client_internal as api;
use dokime_presentation::cycle;
use gpui_kit::*;
use tonic::Status;

pub struct Cycles {
    pub(crate) owner: Option<WeakEntity<Shell>>,
    pub(crate) search: Entity<InputState>,
    pub(crate) range: Entity<DatePickerState>,
}
impl Cycles {
    pub fn new(_: Entity<Session>, _: Route, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search Cycles, Cases, Tests and Suites"));
        let range = cx.new(|cx| DatePickerState::range(w, cx));
        cx.subscribe(&search, |this, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change)
                && let Some(owner) = &this.owner
            {
                let text = input.read(cx).value().trim().to_owned();
                let _ = owner.update(cx, |s, cx| s.search_cycles(text, cx));
            }
        })
        .detach();
        cx.subscribe(&range, |this, _, DatePickerEvent::Change(value), cx| {
            if let Some(owner) = &this.owner
                && let (Some(a), Some(b)) = (value.start(), value.end())
            {
                let date = |d: String| d.parse::<chrono::NaiveDate>().unwrap();
                let _ = owner.update(cx, |s, cx| s.cycle_dates(Some((date(a.date().to_string()), date(b.date().to_string()))), cx));
            }
        })
        .detach();
        Self { owner: None, search, range }
    }
}
impl Render for Cycles {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner.as_ref().and_then(|o| o.update(cx, |s, cx| s.cycles_page(self, w, cx)).ok()).unwrap_or_else(|| div().into_any_element())
    }
}

pub(crate) async fn open_cycles(host: host::Session) -> Result<Vec<api::CycleSummary>, Status> {
    read_open(&host, api::CycleFilter::default()).await
}

pub(crate) async fn read_open(host: &host::Session, mut filter: api::CycleFilter) -> Result<Vec<api::CycleSummary>, Status> {
    if filter.archive == Some(api::ArchiveScope::Archived as i32) {
        return Ok(vec![]);
    }
    filter.archive = Some(api::ArchiveScope::Unarchived as i32);
    let selection = api::CycleSelection {
        sealed: Some(false),
        ..Default::default()
    };
    all(host, filter, selection).await
}

async fn all(host: &host::Session, filter: api::CycleFilter, selection: api::CycleSelection) -> Result<Vec<api::CycleSummary>, Status> {
    let mut rows = vec![];
    let mut cursor = Default::default();
    loop {
        let page = read(host, filter.clone(), selection.clone(), cursor, 256).await?;
        rows.extend(page.cycles);
        if page.next_page_token.is_empty() {
            return Ok(rows);
        }
        cursor = (page.resolved_at, page.next_page_token);
    }
}
pub(crate) type Cursor = (Option<harmos_protocol::model::ReadCut>, String);
pub(crate) async fn read(
    host: &host::Session, filter: api::CycleFilter, selection: api::CycleSelection, (at, token): Cursor, size: u32,
) -> Result<api::CyclesListResponse, Status> {
    let page = Some(api::PageRequest {
        page_size: size,
        page_token: token.clone(),
        ..Default::default()
    });
    let order = api::CycleOrder {
        key: api::CycleOrderKey::UpdatedAt as i32,
        descending: true,
    };
    let options = api::CyclesListOptions {
        at: at.clone(),
        page,
        context: context(host)?,
    };
    let result = host.client().cycles.list_with(selection, filter, order, options).await?;
    if !token.is_empty() && (token == result.next_page_token || at != result.resolved_at) {
        return Err(Status::data_loss("Cycle page changed"));
    }
    Ok(result)
}
pub(crate) async fn parents(host: &host::Session, mut filter: api::CycleFilter) -> Result<Vec<api::CycleSummary>, Status> {
    let text = std::mem::take(&mut filter.text);
    let client = host.client();
    let templates = async {
        let query = text.to_lowercase();
        let suites = client.suites.list_with(api::SuitesListOptions { context: context(host)?, at: None }).await?;
        let mut ids = vec![];
        for suite in suites.values {
            let group = suite.metadata.is_some_and(|m| m.label.to_lowercase().contains(&query));
            ids.extend(
                suite
                    .templates
                    .into_iter()
                    .filter_map(|t| t.metadata)
                    .filter(|m| group || m.label.to_lowercase().contains(&query))
                    .map(|m| m.identifier),
            );
        }
        if ids.is_empty() { Ok(vec![]) } else { executions(host, "", String::new(), ids).await }
    };
    let (cases, templates) = tokio::try_join!(executions(host, "", text.clone(), vec![]), templates)?;
    let ids = cases.into_iter().chain(templates).map(|e| e.cycle_id).collect::<std::collections::BTreeSet<_>>();
    if ids.is_empty() {
        return Ok(vec![]);
    }
    filter.archive.get_or_insert(api::ArchiveScope::All as i32);
    let selection = api::CycleSelection {
        cycle_ids: ids.into_iter().collect(),
        ..Default::default()
    };
    all(host, filter, selection).await
}

pub(crate) fn sealed_cases(c: &api::CycleSummary) -> u64 {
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
        let cycles = Projection::load(session, &[Change::Runtime], open_cycles, cx);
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
        let mut list = v_flex().id("open-cycles").max_h(rems(12.)).overflow_y_scrollbar();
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
                    .h(crate::settings_page::row_height(cx))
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
        body.child(Input::new(&self.search).min_h(crate::settings_page::control_height(cx)))
            .child(list)
            .when(!found, |body| body.child("No Matching Cycles"))
    }
}
