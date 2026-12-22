// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

#[path = "../components/section_title.rs"]
mod section_title;
mod timeline;

#[cfg(test)]
pub(crate) mod tests;

use crate::{
    artifacts::Artifacts,
    components::{self, Cell, Column, CompactTable, Notice, Row, Width, card, markdown, metric},
    connection::host,
    plots::data::Panels,
    state::{Change, Projection, Session},
};
use dokime_client_internal::{self as api, DocumentCardKind, document_binding_result::Kind as Binding, document_card_body::Kind as Body};
use dokime_presentation::{
    document::{Node, assemble},
    format,
};
use dokime_sdk::EvidenceScope;
use gpui_kit::{
    base::TestTextExt,
    component::{ActiveTheme, h_flex, v_flex},
    *,
};
use std::collections::HashSet;
use tonic::Status;

#[derive(Default)]
struct Capture {
    scope: api::DocumentScope,
    notes: Vec<dokime_sdk::OperatorNote>,
    prompts: Vec<api::PromptView>,
    live: bool,
}

pub(crate) fn context(host: &host::Session) -> Result<api::CallOptions, Status> {
    host.call_options().map_err(|e| Status::internal(e.to_string()))
}

async fn read(host: host::Session, mut scope: api::DocumentScope) -> Result<std::sync::Arc<Capture>, Status> {
    let client = host.client();
    if scope.execution_id.is_empty() {
        let options = api::CyclesGetOptions {
            context: context(&host)?,
            ..Default::default()
        };
        let cycle = client.cycles.get_with(&scope.cycle_id, options).await?.cycle.ok_or_else(|| Status::not_found("Reopen the cycle."))?;
        return Ok(std::sync::Arc::new(Capture {
            scope,
            live: !cycle.sealed,
            ..Default::default()
        }));
    }
    let id = &scope.execution_id;
    let detail = client
        .executions
        .get_with(
            id,
            api::ExecutionsGetOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?
        .execution
        .ok_or_else(|| Status::not_found("Reopen the execution."))?;
    scope.cycle_id = detail.cycle_id;
    let execution = dokime_sdk::ExecutionNoteOwner {
        cycle_id: scope.cycle_id.clone(),
        execution_id: id.clone(),
    };
    let owner = dokime_sdk::AnnotationOwnerOwner {
        kind: Some(dokime_sdk::annotation_owner_owner::Kind::Execution(execution)),
    };
    let notes = async {
        let selection = api::AnnotationSelection {
            owner: Some(dokime_sdk::AnnotationOwner { owner: Some(owner) }),
            include_context: true,
        };
        let mut query = api::EvidenceNotesListOptions {
            context: context(&host)?,
            ..Default::default()
        };
        let mut page = client.evidence.notes.list_with(selection.clone(), query.clone()).await?;
        while !page.next_page_token.is_empty() {
            query.at = page.resolved_at.clone();
            query.page = Some(api::PageRequest {
                page_token: page.next_page_token,
                ..Default::default()
            });
            let next = client.evidence.notes.list_with(selection.clone(), query.clone()).await?;
            page.notes.extend(next.notes);
            page.next_page_token = next.next_page_token;
        }
        Ok::<_, Status>(page)
    };
    let prompts = client.prompts.list_with(
        id,
        false,
        api::PromptsListOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
    let (notes, prompts) = tokio::join!(notes, prompts);
    Ok(std::sync::Arc::new(Capture {
        scope,
        notes: notes.unwrap_or_default().notes,
        live: detail.summary.as_ref().is_some_and(|s| s.state() == api::ExecutionState::Open),
        prompts: prompts.map(|p| p.prompts).unwrap_or_default(),
    }))
}

async fn traceability(host: host::Session, scope: EvidenceScope) -> Result<dokime_sdk::TraceabilityGetResponse, Status> {
    let mut options = api::EvidenceTraceabilityGetOptions {
        scope: Some(scope),
        context: context(&host)?,
        ..Default::default()
    };
    let trace = &host.client().evidence.traceability;
    let mut page = trace.get_with(options.clone()).await?;
    while !page.next_page_token.is_empty() {
        options.at = page.resolved_at.clone();
        options.page = Some(api::PageRequest {
            page_token: page.next_page_token,
            ..Default::default()
        });
        let next = trace.get_with(options.clone()).await?;
        page.snapshots.extend(next.snapshots);
        page.next_page_token = next.next_page_token;
    }
    Ok(page)
}

#[derive(Clone)]
enum Section {
    Artifacts(Entity<Artifacts>),
    Report,
    Records(Entity<timeline::Timeline>),
    Traceability(Entity<Projection<dokime_sdk::TraceabilityGetResponse>>),
}

#[derive(PartialEq)]
struct Owner {
    kind: DocumentCardKind,
    scope: EvidenceScope,
    label: SharedString,
    id: SharedString,
}

fn owners(nodes: &[Node<'_>], scopes: &mut Vec<Owner>, defaults: &mut Vec<DocumentCardKind>) {
    use DocumentCardKind::*;
    for node in nodes {
        match node {
            Node::Section { children, .. } | Node::Grid { children, .. } => owners(children, scopes, defaults),
            Node::Card { source, binding, .. } => {
                let Some(Body::Owner(owner)) = source.body.as_ref().and_then(|b| b.kind.as_ref()) else { continue };
                let (kind, fallback) = match owner.kind() {
                    Artifacts | Media => (Artifacts, "Artifacts"),
                    Records => (Records, "Records"),
                    Traceability => (Traceability, "Traceability"),
                    _ => continue,
                };
                defaults.retain(|k| *k != kind);
                if !matches!(binding.result.as_ref().and_then(|r| r.kind.as_ref()), Some(Binding::Literal(true))) {
                    continue;
                }
                let (Some(scope), Some(metadata)) = (&source.scope, &binding.metadata) else { continue };
                if scopes.iter().any(|s| s.kind == kind && s.scope == *scope) {
                    continue;
                }
                let label = binding.metadata.iter().chain(&source.metadata).find(|m| !m.label.is_empty());
                scopes.push(Owner {
                    kind,
                    scope: scope.clone(),
                    label: label.map_or_else(|| fallback.into(), |m| SharedString::from(m.label.clone())),
                    id: format!("evidence-{}", metadata.identifier).into(),
                });
            }
        }
    }
}

pub struct Document {
    pub session: Entity<Session>,
    window: AnyWindowHandle,
    capture: Entity<Projection<std::sync::Arc<Capture>>>,
    toggled: HashSet<String>,
    /// The report's own width, which sets how many cards share a row.
    width: components::ContentWidth,
    watch: Option<Task<()>>,
    pages: Vec<api::DocumentsGetResponse>,
    pending: Vec<api::DocumentsGetResponse>,
    error: Option<String>,
    pub(crate) panels: Panels,
    sections: Vec<(Owner, Section)>,
}

impl Document {
    pub fn new(session: Entity<Session>, scope: api::DocumentScope, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let capture = Projection::load(&session, &[Change::Runtime], move |host| read(host, scope.clone()), cx);
        cx.observe(&capture, |this, capture, cx| {
            if let Some(data) = capture.read(cx).value.clone() {
                let scope = data.scope.clone();
                if this.watch.is_none()
                    && let Some(host) = this.session.read(cx).client.clone()
                {
                    this.follow(host, scope, cx);
                }
            } else {
                this.watch = None;
                this.panels = Panels::default();
                this.pages.clear();
                this.sections.clear();
                this.pending.clear();
                this.error = None;
            }
            cx.notify();
        })
        .detach();
        Self {
            window: window.window_handle(),
            sections: vec![],
            watch: None,
            pages: vec![],
            pending: vec![],
            error: None,
            session,
            capture,
            toggled: HashSet::new(),
            width: Default::default(),
            panels: Panels::default(),
        }
    }

    fn bind(&mut self, scopes: Vec<Owner>, cx: &mut Context<Self>) {
        if self.sections.iter().map(|(key, _)| key).eq(&scopes) {
            return;
        }
        let mut sections = Vec::with_capacity(scopes.len());
        for owner in scopes {
            if let Some(index) = self.sections.iter().position(|(old, _)| old.kind == owner.kind && old.scope == owner.scope) {
                sections.push((owner, self.sections.swap_remove(index).1));
                continue;
            }
            let scope = owner.scope.clone();
            let section = match owner.kind {
                DocumentCardKind::Artifacts => {
                    let files = cx.new(|cx| Artifacts::new(self.session.clone(), scope, self.window, cx));
                    cx.observe(&files, |_, _, cx| cx.notify()).detach();
                    Section::Artifacts(files)
                }
                DocumentCardKind::Records => Section::Records(cx.new(|cx| timeline::Timeline::new(&self.session, scope, cx))),
                DocumentCardKind::Traceability => {
                    let trace = Projection::load(&self.session, &[Change::Runtime], move |host| traceability(host, scope.clone()), cx);
                    cx.observe(&trace, |_, _, cx| cx.notify()).detach();
                    Section::Traceability(trace)
                }
                _ => unreachable!(),
            };
            sections.push((owner, section));
        }
        self.sections = sections;
    }

    fn receive(&mut self, page: api::DocumentsWatchResponse, cx: &mut Context<Self>) {
        let complete = page
            .frames
            .iter()
            .any(|f| matches!(f.frame.as_ref().and_then(|f| f.kind.as_ref()), Some(api::document_frame_frame::Kind::Completion(_))));
        self.pending.push(api::DocumentsGetResponse {
            frames: page.frames,
            resolved_at: page.resolved_at,
            ..Default::default()
        });
        if !complete {
            return;
        }
        self.pages = std::mem::take(&mut self.pending);
        self.error = None;
        if let Some(capture) = &self.capture.read(cx).value {
            match assemble(&self.pages) {
                Ok(doc) => {
                    use DocumentCardKind::*;
                    let execution = &capture.scope.execution_id;
                    let mut defaults = if execution.is_empty() { vec![] } else { vec![Artifacts, Records, Traceability] };
                    let mut scopes = vec![];
                    owners(&doc.nodes, &mut scopes, &mut defaults);
                    // Executions supply built-in sections only for evidence the document did not declare.
                    scopes.extend(defaults.into_iter().map(|kind| Owner {
                        kind,
                        scope: EvidenceScope {
                            execution_id: Some(execution.clone()),
                            ..Default::default()
                        },
                        label: SharedString::default(),
                        id: SharedString::default(),
                    }));
                    self.bind(scopes, cx);
                }
                Err(e) => {
                    self.sections.clear();
                    self.error = Some(e.into());
                }
            }
        }
        cx.notify();
    }

    fn follow(&mut self, host: host::Session, scope: api::DocumentScope, cx: &mut Context<Self>) {
        let reopen = (host.clone(), scope.clone());
        self.watch = Some(crate::client::follow(
            cx,
            async move {
                host.client()
                    .documents
                    .watch_with(
                        scope,
                        api::DocumentsWatchOptions {
                            context: context(&host)?,
                            ..Default::default()
                        },
                    )
                    .await
            },
            move |this, result, cx| {
                match result {
                    Ok(Some(page)) if page.resync_required.is_none() => return this.receive(page, cx),
                    Ok(None) if !this.pages.is_empty() && this.pending.is_empty() => return,
                    Err(_) if host::reopen(this.capture.read(cx).value.as_ref().is_some_and(|c| c.live), &result) => {
                        let (host, scope) = reopen.clone();
                        this.pending.clear();
                        this.watch = Some(cx.spawn(async move |this, cx| {
                            let _ = this.update(cx, |this, cx| this.follow(host, scope, cx));
                        }));
                        return;
                    }
                    Ok(Some(_)) => this.error = Some("Document Changed".into()),
                    Ok(None) => this.error = Some("Document incomplete. Reopen the document.".into()),
                    Err(e) => this.error = Some(crate::client::reason(&e).to_owned()),
                }
                this.pending.clear();
                cx.notify();
            },
        ));
    }

    fn grid(&self, nodes: &[Node<'_>], data: &Capture, path: &str, width: f32, cx: &mut Context<Self>) -> Div {
        let mut grid = div().grid().grid_cols(12).gap_3().w_full();
        for (i, node) in nodes.iter().enumerate().filter(|(_, node)| report_node(node)) {
            let key = format!("{path}/{i}");
            let (cols, rows) = node.span(12);
            let span = cols[[640., 768., 1024., 1280.].partition_point(|&w| w <= width)];
            let w = width * span as f32 / 12.;
            let content = match node {
                Node::Section {
                    metadata, loading, unavailable, children, ..
                } => {
                    // Every section starts collapsed; a tap opens it.
                    let closed = !self.toggled.contains(&key);
                    let toggle = key.clone();
                    let title = section_title::section_title(&metadata.label, closed, cx)
                        .min_h(crate::settings_page::row_height(cx))
                        .id(SharedString::from(key.clone()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.toggled.remove(&toggle) {
                                this.toggled.insert(toggle.clone());
                            }
                            cx.notify();
                        }))
                        .test_support()
                        .aria_label(metadata.label.clone());
                    let mut section = v_flex().gap_2().child(title).children(
                        (!metadata.description.is_empty())
                            .then(|| div().text_color(cx.theme().muted_foreground).child(metadata.description.clone())),
                    );
                    if !closed {
                        section = if let Some(reason) = unavailable {
                            section.child(components::notice_card(Notice::Failed(reason.to_string().into()), cx))
                        } else if *loading {
                            section.child(components::notice_card(Notice::Loading, cx))
                        } else {
                            section.child(self.grid(children, data, &key, w, cx))
                        }
                    }
                    section
                }
                Node::Grid { children, .. } => self.grid(children, data, &key, w, cx),
                Node::Card { source, binding, rows, groups, .. } => {
                    let mut body = v_flex().gap_2();
                    let heading = binding.metadata.as_ref().or(source.metadata.as_ref()).filter(|m| !m.label.is_empty());
                    let result = binding.result.as_ref().and_then(|r| r.kind.as_ref());
                    if !matches!(result, Some(Binding::Plot(_)))
                        && let Some(m) = heading
                    {
                        body = body.child(div().text_lg().child(m.label.clone()).test_text(m.label.clone()));
                    }
                    match result {
                        Some(Binding::Plot(def)) => {
                            body = body.child(self.panels.panel(
                                def,
                                heading.map(|m| (m.label.as_str(), m.description.as_str())),
                                data.live.then(|| data.scope.clone()),
                                data.live,
                                cx,
                            ))
                        }
                        Some(Binding::Failure(e)) => body = body.child(components::notice(Notice::Failed(e.message.clone().into()), cx)),
                        Some(Binding::Pending(_)) => body = body.child(components::notice(Notice::Waiting("Waiting for Data".into()), cx)),
                        _ => {
                            if let Some(Body::Markdown(s)) = source.body.as_ref().and_then(|b| b.kind.as_ref()) {
                                body = body.child(markdown(SharedString::from(key.clone()), s.clone()))
                            }
                        }
                    }
                    for group in groups {
                        if let Some(m) = &group.group.metadata {
                            body = body.child(m.label.clone().test_text(m.label.clone()));
                        }
                        body =
                            body.child(h_flex().flex_wrap().gap_4().children(group.tiles.iter().map(|t| {
                                metric(t.label.clone(), t.text.clone(), cx).test_text(t.text.clone()).child(t.detail.to_owned())
                            })));
                    }
                    if let Some(first) = rows.first() {
                        let keys: Vec<_> = first.keys().cloned().collect();
                        body = body.child(
                            CompactTable {
                                id: format!("{key}-table").into(),
                                selected: None,
                                columns: keys
                                    .iter()
                                    .map(|k| Column {
                                        label: format::title(k).into(),
                                        width: Width::Rest,
                                    })
                                    .collect(),
                                rows: rows
                                    .iter()
                                    .map(|row| Row {
                                        cells: keys.iter().map(|k| Cell::Text(row.get(k).cloned().unwrap_or_default().into())).collect(),
                                        open: None,
                                    })
                                    .collect(),
                            }
                            .render(cx),
                        );
                    }
                    if matches!(binding.result.as_ref().and_then(|r| r.kind.as_ref()), Some(Binding::Plot(_))) {
                        body
                    } else {
                        card(body, cx)
                    }
                }
            };
            grid = grid.child(content.col_span(span as u16).row_span(rows.min(65535) as u16).min_w_0());
        }
        grid
    }
}

impl Document {
    fn render_section(
        &mut self, section: Section, id: SharedString, label: SharedString, data: &Capture, window: &mut Window, cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut actions = vec![];
        let (title, subtitle, body) = match section {
            Section::Artifacts(files) => {
                if !data.scope.execution_id.is_empty() && !data.live && files.read(cx).empty(cx) {
                    return div().into_any_element();
                }
                ("Artifacts", "Files and Media", files.into_any_element())
            }
            Section::Report => {
                let notes =
                    data.notes.iter().filter(|n| n.scope.as_ref().and_then(|s| s.execution_id.as_ref()) == Some(&data.scope.execution_id));
                self.panels.annotations(&data.prompts, notes, cx);
                self.panels.begin(self.session.read(cx).client.clone(), data.live, window, cx);
                if self.pages.is_empty() {
                    return notice(self.error.as_deref(), cx);
                }
                let doc = match assemble(&self.pages) {
                    Ok(doc) => doc,
                    Err(e) => return notice(Some(e), cx),
                };
                let mut report = v_flex()
                    .gap_3()
                    .children(self.error.clone().map(|e| components::notice_card(Notice::Failed(e.into()), cx)))
                    .children(doc.warnings.iter().map(|w| w.message.clone()));
                if doc.nodes.iter().any(report_node) {
                    let width = self.width.get(window);
                    report = report.relative().child(self.width.probe(cx.entity_id())).child(self.grid(
                        &doc.nodes,
                        data,
                        "root",
                        width.into(),
                        cx,
                    ));
                } else if data.live {
                    report = report.child(components::notice_card(Notice::Waiting("No Report Data Yet".into()), cx));
                } else if doc.warnings.is_empty() {
                    report = report.child(components::notice_card(Notice::Empty("No Report Data".into()), cx));
                }
                actions.push(self.time_window(data.live, cx));
                let title = if !data.scope.execution_id.is_empty() {
                    "Execution Document"
                } else if !data.scope.case_id.is_empty() {
                    "Case Document"
                } else {
                    "Cycle Document"
                };
                (title, "Measurements and Analysis", report.into_any_element())
            }
            Section::Records(records) => ("Records", "Newest First", records.into_any_element()),
            Section::Traceability(trace) => {
                let state = trace.read(cx);
                let failure =
                    state.error.as_ref().map(|e| components::notice_card(Notice::Failed(crate::client::reason(e).to_owned().into()), cx));
                let body = match &state.value {
                    Some(page) => {
                        let groups = dokime_presentation::traceability::groups(&page.snapshots);
                        let data = if groups.is_empty() {
                            // An empty section still reads as a card, like every other section.
                            components::notice_card(Notice::Empty("No Traceability Recorded".into()), cx)
                        } else {
                            // Masonry: each section is its own table, placed in the shortest column.
                            let width = f32::from(match self.width.get(window) {
                                w if w > px(0.) => w,
                                _ => window.viewport_size().width,
                            });
                            let count = if width < 768. {
                                1
                            } else if width < 1440. {
                                2
                            } else {
                                3
                            };
                            let mut columns: Vec<(usize, Div)> = (0..count).map(|_| (0, v_flex().flex_1().min_w_0().gap_3())).collect();
                            for (i, group) in groups.into_iter().enumerate() {
                                let height = group.rows.len() + 2;
                                // Each section is its own small card of Parameter / Value rows; the
                                // text is a size down, as context rather than results.
                                use gpui_kit::component::{Sizable as _, button::ButtonVariants as _};
                                let theme = cx.theme();
                                let muted = theme.muted_foreground;
                                let mono = theme.mono_font_family.clone();
                                let rows = group.rows.into_iter().enumerate().map(|(r, row)| {
                                    let copy = row.text.clone();
                                    h_flex()
                                        .w_full()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            h_flex()
                                                .w(relative(0.4))
                                                .flex_none()
                                                .min_w_0()
                                                .gap_1()
                                                .child({
                                                    // One line each; a cut-off name or value shows in full on hover.
                                                    let full = SharedString::from(row.label.clone());
                                                    div()
                                                        .id(SharedString::from(format!("trace-label-{i}-{r}")))
                                                        .min_w_0()
                                                        .truncate()
                                                        .tooltip(move |w, cx| {
                                                            gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                                                        })
                                                        .child(row.label)
                                                })
                                                .children(
                                                    (!row.unit.is_empty()).then(|| div().flex_none().text_color(muted).child(row.unit)),
                                                ),
                                        )
                                        .child({
                                            let full = SharedString::from(row.text.clone());
                                            div()
                                                .id(SharedString::from(format!("trace-value-{i}-{r}")))
                                                .flex_1()
                                                .min_w_0()
                                                .font_family(mono.clone())
                                                .truncate()
                                                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(w, cx))
                                                .child(row.text)
                                        })
                                        .child(
                                            gpui_kit::component::button::Button::new(SharedString::from(format!("copy-{i}-{r}")))
                                                .ghost()
                                                .xsmall()
                                                .icon(gpui_kit::assets::IconName::Copy)
                                                .tooltip("Copy Value")
                                                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))),
                                        )
                                });
                                let table = v_flex()
                                    .id(SharedString::from(format!("traceability-{i}")))
                                    .w_full()
                                    .min_w_0()
                                    .p_3()
                                    .gap_1()
                                    .text_xs()
                                    .rounded(theme.radius)
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        div()
                                            .pb_1()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_normal()
                                            .child(group.title.to_owned()),
                                    )
                                    .children(rows);
                                let shortest = columns.iter_mut().min_by_key(|(h, _)| *h).expect("one column at least");
                                shortest.0 += height;
                                shortest.1 = std::mem::replace(&mut shortest.1, div()).child(table);
                            }
                            h_flex().items_start().gap_3().children(columns.into_iter().map(|(_, column)| column))
                        };
                        v_flex().gap_3().children(failure).child(data)
                    }
                    None => failure.unwrap_or_else(|| components::notice_card(Notice::Loading, cx)),
                };
                ("Traceability", "Execution Context", body.into_any_element())
            }
        };
        let id = if id.is_empty() { title.into() } else { id };
        let title = if label.is_empty() { title.into() } else { label };
        let content = crate::components::Section {
            title: title.clone(),
            subtitle: subtitle.into(),
            actions,
            body,
        }
        .render(cx);
        content.id(id).flex_none().w_full().test_support().aria_label(title).into_any_element()
    }
}

impl Document {
    /// The document's Time Window, one choice for every plot that keeps no window of its own.
    fn time_window(&self, live: bool, cx: &mut Context<Self>) -> AnyElement {
        use component::{Selectable as _, Sizable as _};
        use dokime_presentation::plots::{WINDOWS, window_label};
        let current = self.panels.window(live).unwrap_or(None);
        let doc = cx.weak_entity();
        component::button::ButtonGroup::new("time-window")
            .outline()
            .small()
            .children(
                WINDOWS
                    .into_iter()
                    .enumerate()
                    .map(|(i, w)| component::button::Button::new(("time-window", i)).label(window_label(w)).selected(current == w)),
            )
            .on_click(move |picked: &Vec<usize>, _, cx| {
                if let Some(&i) = picked.first() {
                    let _ = doc.update(cx, |doc, cx| {
                        doc.panels.window = Some(WINDOWS[i]);
                        cx.notify();
                    });
                }
            })
            .into_any_element()
    }
}

impl Render for Document {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let capture = self.capture.read(cx);
        let Some(data) = capture.value.clone() else {
            return notice(capture.error.as_ref().map(crate::client::reason), cx);
        };
        if self.sections.is_empty() && self.pages.is_empty() {
            return notice(self.error.as_deref(), cx);
        }
        let mut view = v_flex().gap_6().id("inline-report").aria_label("Report").w_full().flex_none().test_support();
        let mut sections = vec![(Section::Report, SharedString::default(), SharedString::default())];
        for (owner, section) in &self.sections {
            let entry = (section.clone(), owner.id.clone(), owner.label.clone());
            if matches!(section, Section::Artifacts(_)) {
                sections.insert(0, entry);
            } else {
                sections.push(entry);
            }
        }
        for (section, id, label) in sections {
            view = view.child(self.render_section(section, id, label, &data, window, cx));
        }
        view.into_any_element()
    }
}

fn notice(error: Option<&str>, cx: &App) -> AnyElement {
    let state = match error {
        Some(message) => components::notice_card_with(Notice::Failed("Document Unavailable".into()), Some(message.to_owned().into()), cx),
        None => components::notice_card(Notice::Loading, cx),
    };
    div()
        .id("document-notice")
        .w_full()
        .child(state)
        .test_support()
        .aria_label(if error.is_some() { "Document Unavailable" } else { "Loading Document" })
        .into_any_element()
}

pub(crate) fn note_heading(note: &dokime_sdk::OperatorNote) -> Option<String> {
    use chrono::{Local, TimeZone};
    let t = note.created_at?;
    let time = Local.timestamp_opt(t.seconds, t.nanos as u32).single()?;
    let stamp = time.format(if time.date_naive() == Local::now().date_naive() { "%H:%M:%S" } else { "%Y-%m-%d %H:%M:%S" });
    let author = match note.author.as_deref() {
        Some("local-client" | "") | None => "Operator",
        Some(name) => name,
    };
    Some(format!("{stamp} · {author}"))
}

pub(crate) fn local_offset(seconds: i64) -> time::UtcOffset {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(seconds, 0)
        .single()
        .and_then(|t| time::UtcOffset::from_whole_seconds(t.offset().local_minus_utc()).ok())
        .unwrap_or(time::UtcOffset::UTC)
}

fn report_node(node: &Node<'_>) -> bool {
    match node {
        Node::Section { loading, unavailable, children, .. } => *loading || unavailable.is_some() || children.iter().any(report_node),
        Node::Grid { children, .. } => children.iter().any(report_node),
        Node::Card { source, binding, .. } => {
            !matches!(binding.result.as_ref().and_then(|r| r.kind.as_ref()), Some(Binding::Literal(true)))
                || !matches!(source.body.as_ref().and_then(|b| b.kind.as_ref()), Some(Body::Owner(_)))
        }
    }
}
