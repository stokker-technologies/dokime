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
    components::{card, empty_state, markdown, metric},
    connection::host,
    plots::data::Panels,
    state::{Change, Projection, Session},
};
use dokime_client_internal::{self as api, DocumentCardKind, document_binding_result::Kind as Binding, document_card_body::Kind as Body};
use dokime_presentation::{
    cycle,
    document::{Node, assemble},
    format,
};
use gpui_kit::{
    base::TestTextExt,
    component::{ActiveTheme, h_flex, v_flex},
    *,
};
use std::collections::HashSet;
use tonic::Status;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub execution: String,
}

struct Capture {
    scope: api::DocumentScope,
    title: String,
    status: String,
    notes: Result<api::NotesListResponse, Status>,
    trace: Result<dokime_sdk::TraceabilityGetResponse, Status>,
    prompts: Vec<api::PromptView>,
    choices: std::sync::Arc<[dokime_sdk::DataExpression]>,
    live: bool,
    steps: Result<api::ExecutionsStepsResponse, Status>,
}

pub(crate) fn context(host: &host::Session) -> Result<api::CallOptions, Status> {
    host.call_options().map_err(|e| Status::internal(e.to_string()))
}

async fn read(host: host::Session, id: String) -> Result<std::sync::Arc<Capture>, Status> {
    let client = host.client();
    let detail = client
        .executions
        .get_with(
            &id,
            api::ExecutionsGetOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?
        .execution
        .ok_or_else(|| Status::not_found("Execution unavailable"))?;
    let scope = api::DocumentScope {
        cycle_id: detail.cycle_id.clone(),
        execution_id: id.clone(),
    };
    let steps = client.executions.steps_with(
        &id,
        api::ExecutionsStepsOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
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
    let trace = client.evidence.traceability.get_with(api::EvidenceTraceabilityGetOptions {
        scope: detail.scope.clone(),
        context: context(&host)?,
        ..Default::default()
    });
    let prompts = client.prompts.list_with(
        &id,
        false,
        api::PromptsListOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
    let schemas = client.executions.schemas.get_with(
        &id,
        api::ExecutionsSchemasGetOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
    let (steps, notes, trace, prompts, schemas) = tokio::join!(steps, notes, trace, prompts, schemas);
    let mut choices = vec![];
    for stream in schemas.iter().flat_map(|s| &s.streams) {
        for column in &stream.columns {
            use dokime_sdk::ValueType::*;
            if !matches!(column.value_type(), Integer | UnsignedInteger | Number) {
                continue;
            }
            let Some(m) = &column.metadata else { continue };
            let label = stream.metadata.as_ref().map_or_else(|| m.label.clone(), |s| format!("{} · {}", s.label, m.label));
            let field = dokime_sdk::FieldReference {
                identifier: stream.stream.clone(),
                field: m.identifier.clone(),
            };
            choices.push(dokime_sdk::DataExpression {
                label,
                kind: Some(dokime_sdk::data_expression::Kind::Stream(field)),
            });
        }
    }
    Ok(std::sync::Arc::new(Capture {
        scope,
        notes,
        trace,
        live: detail.summary.as_ref().is_some_and(|s| s.state() == api::ExecutionState::Open),

        choices: choices.into(),
        prompts: prompts.map(|p| p.prompts).unwrap_or_default(),
        status: cycle::execution_label(&detail).into(),
        title: detail
            .admitted_template
            .as_ref()
            .map(|m| m.label.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Execution Document".into()),
        steps,
    }))
}

pub struct Document {
    pub session: Entity<Session>,
    pub source: Source,
    capture: Entity<Projection<std::sync::Arc<Capture>>>,
    toggled: HashSet<String>,
    watch: Option<Task<()>>,
    pages: Vec<api::DocumentsGetResponse>,
    pending: Vec<api::DocumentsGetResponse>,
    error: Option<String>,
    pub(crate) panels: Panels,
    timeline: Entity<timeline::Timeline>,
    artifacts: Entity<Artifacts>,
}

impl Document {
    pub fn new(session: Entity<Session>, source: Source, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = source.execution.clone();
        let capture = Projection::load(&session, &[Change::Runtime], move |host| read(host, id.clone()), cx);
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
                this.pending.clear();
                this.error = None;
            }
            cx.notify();
        })
        .detach();
        let timeline = cx.new(|cx| timeline::Timeline::new(&session, source.execution.clone(), cx));
        let artifacts = cx.new(|cx| Artifacts::embedded(session.clone(), source.execution.clone(), window, cx));
        cx.observe(&artifacts, |_, _, cx| cx.notify()).detach();
        Self {
            artifacts,
            timeline,
            watch: None,
            pages: vec![],
            pending: vec![],
            error: None,
            session,
            source,
            capture,
            toggled: HashSet::new(),
            panels: Panels::default(),
        }
    }

    fn follow(&mut self, host: host::Session, scope: api::DocumentScope, cx: &mut Context<Self>) {
        self.watch = Some(crate::client::follow(
            cx,
            async move {
                host.client()
                    .documents
                    .watch_with(
                        scope,
                        "",
                        api::DocumentsWatchOptions {
                            context: context(&host)?,
                            ..Default::default()
                        },
                    )
                    .await
            },
            |this, result, cx| {
                match result {
                    Ok(page) if page.resync_required.is_none() => {
                        let complete = page.frames.iter().any(|f| {
                            matches!(f.frame.as_ref().and_then(|f| f.kind.as_ref()), Some(api::document_frame_frame::Kind::Completion(_)))
                        });
                        this.pending.push(api::DocumentsGetResponse {
                            frames: page.frames,
                            resolved_at: page.resolved_at,
                            ..Default::default()
                        });
                        if !complete {
                            return;
                        }
                        this.pages = std::mem::take(&mut this.pending);
                        this.error = None;
                    }
                    Ok(_) => {
                        this.pending.clear();
                        this.error = Some("Document Changed".into());
                        this.watch = None;
                    }
                    Err(e) if e.message() == "Stream ended" && !this.pages.is_empty() => return,
                    Err(e) => {
                        this.pending.clear();
                        this.error = Some(e.message().to_owned());
                        this.watch = None;
                    }
                }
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
                    metadata,
                    collapsed,
                    loading,
                    unavailable,
                    children,
                } => {
                    let closed = *collapsed ^ self.toggled.contains(&key);
                    let toggle = key.clone();
                    let title = section_title::section_title(&metadata.label, closed)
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
                            section.child(reason.to_string())
                        } else if *loading {
                            section.child("Loading…")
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
                            body = body.child(self.panels.panel(def, heading.map(|m| m.label.as_str()), &data.choices, cx))
                        }
                        Some(Binding::Failure(e)) => body = body.child(e.message.clone()),
                        Some(Binding::Pending(_)) => body = body.child("Waiting for Data"),
                        _ => {
                            if let Some(Body::Markdown(s)) = source.body.as_ref().and_then(|b| b.kind.as_ref()) {
                                body = body.child(markdown(SharedString::from(key), s.clone()))
                            }
                        }
                    }
                    for group in groups {
                        if let Some(m) = &group.group.metadata {
                            body = body.child(m.label.clone());
                        }
                        body =
                            body.child(h_flex().flex_wrap().gap_4().children(
                                group.tiles.iter().map(|t| metric(t.label.clone(), t.text.clone(), cx).child(t.detail.to_owned())),
                            ));
                    }
                    if let Some(first) = rows.first() {
                        body = body.child(h_flex().gap_2().children(first.keys().map(|k| div().flex_1().child(format::title(k)))));
                        for row in rows {
                            body = body.child(
                                h_flex()
                                    .gap_2()
                                    .children(first.keys().map(|k| div().flex_1().child(row.get(k).cloned().unwrap_or_default()))),
                            );
                        }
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

#[derive(Clone, Copy, PartialEq)]
pub enum Section {
    StepsAndCriteria,
    OperatorNotes,
    Artifacts,
    Report,
    Records,
    Traceability,
}

pub struct DocumentSection {
    document: Entity<Document>,
    section: Section,
}

impl Render for DocumentSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.document.update(cx, |doc, cx| doc.render_section(self.section, window, cx))
    }
}

impl Document {
    /// Create once per section. The parent owns scrolling and all sections share this document.
    pub fn section(document: &Entity<Self>, section: Section, cx: &mut App) -> Entity<DocumentSection> {
        cx.new(|cx| {
            cx.observe(document, |_, _, cx| cx.notify()).detach();
            DocumentSection { document: document.clone(), section }
        })
    }

    fn render_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let capture = self.capture.read(cx);
        let Some(data) = capture.value.clone() else {
            return notice(capture.error.as_ref().map(|e| e.message()));
        };
        let (title, subtitle, body) = match section {
            Section::StepsAndCriteria => {
                let body = match &data.steps {
                    Ok(page) => {
                        let rows = cycle::step_rows(page, None);
                        if rows.is_empty() {
                            return div().into_any_element();
                        }
                        v_flex().gap_2().children(rows.into_iter().map(|row| {
                            h_flex()
                                .gap_3()
                                .child(div().min_w_0().flex_1().child(row.label.to_owned()).test_text(row.label.to_owned()))
                                .child(row.status)
                                .children(row.duration)
                                .child(row.message.to_owned())
                        }))
                    }
                    Err(e) => div().child(e.message().to_owned()),
                };
                ("Steps & Criteria", "Execution Progress and Results", body.into_any_element())
            }
            Section::OperatorNotes => {
                let body = match &data.notes {
                    Ok(page) if page.notes.is_empty() => return div().into_any_element(),
                    Ok(page) => v_flex().gap_2().children(page.notes.iter().map(|note| {
                        v_flex()
                            .gap_1()
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(note_heading(note).unwrap_or_default()))
                            .child(note.message.clone().test_text(note.message.clone()))
                    })),
                    Err(e) => div().child(e.message().to_owned()),
                };
                ("Operator Notes", "Notes Recorded During the Execution", body.into_any_element())
            }
            Section::Artifacts => {
                if !data.live && self.artifacts.read(cx).empty(cx) {
                    return div().into_any_element();
                }
                ("Artifacts", "Files and Media", self.artifacts.clone().into_any_element())
            }
            Section::Report => {
                let notes = data
                    .notes
                    .iter()
                    .flat_map(|page| &page.notes)
                    .filter(|n| n.scope.as_ref().and_then(|s| s.execution_id.as_ref()) == Some(&data.scope.execution_id));
                self.panels.annotations(&data.prompts, notes, cx);
                self.panels.begin(self.session.read(cx).client.clone(), window, cx);
                if self.pages.is_empty() {
                    return notice(self.error.as_deref());
                }
                let doc = match assemble(&self.pages) {
                    Ok(doc) => doc,
                    Err(e) => return notice(Some(e)),
                };
                let mut report = v_flex().gap_3().children(self.error.clone()).children(doc.warnings.iter().map(|w| w.message.clone()));
                if doc.nodes.iter().any(report_node) {
                    report = report.child(self.grid(&doc.nodes, &data, "root", window.viewport_size().width.into(), cx));
                } else if data.live {
                    report = report.child("No Report Data Yet");
                } else if doc.warnings.is_empty() {
                    return div().into_any_element();
                }
                ("Report", "Measurements and Analysis", report.into_any_element())
            }
            Section::Records => ("Records", "Newest First", self.timeline.clone().into_any_element()),
            Section::Traceability => {
                let body = match &data.trace {
                    Ok(page) => {
                        let groups = dokime_presentation::traceability::groups(&page.snapshots);
                        if groups.is_empty() && !data.live {
                            return div().into_any_element();
                        }
                        if groups.is_empty() {
                            div().child("No Traceability Recorded")
                        } else {
                            v_flex().gap_3().children(groups.into_iter().map(|group| {
                                v_flex().gap_2().child(group.title.to_owned().test_text(group.title.to_owned())).children(
                                    group
                                        .rows
                                        .into_iter()
                                        .map(|row| h_flex().gap_3().child(div().flex_1().child(row.label)).child(row.text)),
                                )
                            }))
                        }
                    }
                    Err(e) => div().child(e.message().to_owned()),
                };
                ("Traceability", "Execution Context", body.into_any_element())
            }
        };
        let content = crate::components::Section {
            title: title.into(),
            subtitle: subtitle.into(),
            actions: vec![],
            body,
        }
        .render(cx);
        content.id(title).flex_none().w_full().test_support().aria_label(title).into_any_element()
    }
}

impl Render for Document {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let capture = self.capture.read(cx);
        let Some(data) = capture.value.clone() else {
            return notice(capture.error.as_ref().map(|e| e.message()));
        };
        let title = data.title.clone();
        let mut view = v_flex().id("document").size_full().overflow_y_scroll().p_4().gap_4().child(
            h_flex()
                .gap_3()
                .child(div().flex_1().text_2xl().child(title))
                .child(div().text_color(cx.theme().muted_foreground).child(format!("Result · {}", data.status))),
        );
        for section in [
            Section::StepsAndCriteria,
            Section::OperatorNotes,
            Section::Artifacts,
            Section::Report,
            Section::Records,
            Section::Traceability,
        ] {
            view = view.child(self.render_section(section, window, cx));
        }
        view.test_support().into_any_element()
    }
}

fn notice(error: Option<&str>) -> AnyElement {
    let state = match error {
        Some(message) => empty_state("Document Unavailable", message.to_owned()),
        None => empty_state("Loading Document", String::new()),
    };
    div()
        .id("document-notice")
        .w_full()
        .min_h(px(128.))
        .flex()
        .items_center()
        .justify_center()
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
        Node::Card { source, .. } => {
            !matches!(source.body.as_ref().and_then(|b|b.kind.as_ref()),Some(Body::Owner(o)) if o.kind()!=DocumentCardKind::Plot)
        }
    }
}
