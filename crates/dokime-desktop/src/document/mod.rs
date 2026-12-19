// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod timeline;
use crate::{
    components::{card, empty_state, markdown, metric},
    connection::host,
    plots::data::Panels,
    route::Route,
    state::{Change, Projection, Session},
};
use dokime_client_internal::{self as api, DocumentCardKind, document_binding_result::Kind as Binding, document_card_body::Kind as Body};
use dokime_presentation::{
    cycle,
    document::{Node, assemble},
    format,
};
use gpui_kit::{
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
    status: String,
    notes: Result<api::NotesListResponse, Status>,
    trace: Result<dokime_sdk::TraceabilityGetResponse, Status>,
    prompts: Vec<api::PromptView>,
    choices: std::sync::Arc<[dokime_sdk::DataExpression]>,
    files: Result<Vec<dokime_sdk::ArtifactMetadata>, Status>,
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
    let notes = client.evidence.notes.list_with(
        api::AnnotationSelection {
            owner: Some(dokime_sdk::AnnotationOwner { owner: Some(owner) }),
            include_context: true,
        },
        api::EvidenceNotesListOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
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
    let files = crate::artifacts::transfer::list(host.clone(), id.clone());
    let (steps, notes, trace, prompts, schemas, files) = tokio::join!(steps, notes, trace, prompts, schemas, files);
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
        files,

        choices: choices.into(),
        prompts: prompts.map(|p| p.prompts).unwrap_or_default(),
        status: cycle::execution_label(&detail).into(),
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
}

impl Document {
    pub fn new(session: Entity<Session>, source: Source, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = source.execution.clone();
        let capture = Projection::load(&session, &[Change::Runtime], move |host| read(host, id.clone()), cx);
        cx.observe(&capture, |this, capture, cx| {
            let scope = capture.read(cx).value.as_ref().map(|data| data.scope.clone());
            if let Some(scope) = scope {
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
        Self {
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
                        "default",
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

    fn owner(&self, kind: DocumentCardKind, data: &Capture, cx: &mut Context<Self>) -> Div {
        use DocumentCardKind::*;
        let mut list = v_flex().gap_2();
        match kind {
            Steps | Criteria => match &data.steps {
                Ok(page) => {
                    for row in cycle::step_rows(page, None) {
                        if matches!(row.record, cycle::Record::Step(_)) == (kind == Steps) {
                            list = list.child(
                                h_flex()
                                    .gap_3()
                                    .child(div().flex_1().child(row.label.to_owned()))
                                    .child(row.status)
                                    .children(row.duration)
                                    .child(row.message.to_owned()),
                            );
                        }
                    }
                }
                Err(e) => list = list.child(e.message().to_owned()),
            },
            Records => list = list.child(self.timeline.clone()),
            Notes => match &data.notes {
                Ok(page) => {
                    for note in &page.notes {
                        list = list.child(v_flex().gap_1().children(note.author.clone()).child(note.message.clone()));
                    }
                }
                Err(e) => list = list.child(e.message().to_owned()),
            },
            Traceability => match &data.trace {
                Ok(page) => {
                    for group in dokime_presentation::traceability::groups(&page.snapshots) {
                        list = list.child(group.title.to_owned()).children(
                            group.rows.into_iter().map(|row| h_flex().gap_3().child(div().flex_1().child(row.label)).child(row.text)),
                        );
                    }
                }
                Err(e) => list = list.child(e.message().to_owned()),
            },
            Artifacts | Media => {
                use dokime_presentation::artifacts;
                match &data.files {
                    Ok(files) => {
                        for file in files.iter().filter(|a| artifacts::media_kind(a).is_some() == (kind == Media)) {
                            list = list.child(
                                h_flex()
                                    .gap_3()
                                    .child(div().flex_1().child(artifacts::display_path(&file.filename)))
                                    .child(artifacts::size(file.size_bytes)),
                            );
                        }
                    }
                    Err(e) => list = list.child(e.message().to_owned()),
                }
                let id = self.source.execution.clone();
                list = list.child(div().id(("files", kind as usize)).cursor_pointer().child("View Artifacts").on_click(cx.listener(
                    move |this, _, _, cx| this.session.update(cx, |s, cx| s.navigate(Route::Artifacts { execution: id.clone() }, cx)),
                )))
            }
            _ => {}
        }
        list
    }

    fn grid(&self, nodes: &[Node<'_>], data: &Capture, path: &str, width: f32, cx: &mut Context<Self>) -> Div {
        let mut grid = div().grid().grid_cols(12).gap_3().w_full();
        for (i, node) in nodes.iter().enumerate() {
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
                    let title = div()
                        .id(SharedString::from(key.clone()))
                        .cursor_pointer()
                        .text_xl()
                        .child(format!(
                            "{}  {}",
                            if closed { "›" } else { "⌄" },
                            if metadata.label.is_empty() { "Overview" } else { &metadata.label }
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.toggled.remove(&toggle) {
                                this.toggled.insert(toggle.clone());
                            }
                            cx.notify();
                        }));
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
                    if let Some(m) = binding.metadata.as_ref().or(source.metadata.as_ref()).filter(|m| !m.label.is_empty()) {
                        body = body.child(div().text_lg().child(m.label.clone()));
                    }
                    match binding.result.as_ref().and_then(|r| r.kind.as_ref()) {
                        Some(Binding::Plot(def)) => body = body.child(self.panels.panel(def, &data.choices, cx)),
                        Some(Binding::Failure(e)) => body = body.child(e.message.clone()),
                        Some(Binding::Pending(_)) => body = body.child("Waiting for Data"),
                        _ => match source.body.as_ref().and_then(|b| b.kind.as_ref()) {
                            Some(Body::Markdown(s)) => body = body.child(markdown(SharedString::from(key), s.clone())),
                            Some(Body::Owner(o)) => body = body.child(self.owner(o.kind(), data, cx)),
                            _ => {}
                        },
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
                    card(body, cx)
                }
            };
            grid = grid.child(content.col_span(span as u16).row_span(rows.min(65535) as u16).min_w_0());
        }
        grid
    }
}

impl Render for Document {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.panels.begin(self.session.read(cx).client.clone(), window, cx);
        let capture = self.capture.read(cx);
        let Some(data) = capture.value.clone() else {
            return match &capture.error {
                Some(e) => notice(Some(e.message().rsplit(": ").next().unwrap_or("Unable to read the execution."))),
                None => notice(None),
            };
        };
        self.panels.prompts.clone_from(&data.prompts);
        if self.pages.is_empty() {
            return match &self.error {
                Some(e) => notice(Some(e)),
                None => notice(None),
            };
        }
        let doc = match assemble(&self.pages) {
            Ok(d) => d,
            Err(e) => return notice(Some(e)),
        };
        let mut view = v_flex()
            .id("document")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_4()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        div().flex_1().text_2xl().child(
                            doc.header
                                .metadata
                                .as_ref()
                                .filter(|m| !m.label.is_empty())
                                .map_or_else(|| "Execution Document".into(), |m| m.label.clone()),
                        ),
                    )
                    .child(div().text_color(cx.theme().muted_foreground).child(format!("Result · {}", data.status))),
            )
            .children(self.error.clone());
        if doc.nodes.is_empty() {
            view = view.child(empty_state("No Document", ""));
        }
        view = view.children(doc.warnings.iter().map(|w| w.message.clone()));
        view = view.child(self.grid(&doc.nodes, &data, "root", window.viewport_size().width.into(), cx));
        for (kind, title) in [(DocumentCardKind::Records, "Records"), (DocumentCardKind::Traceability, "Traceability")] {
            if !contains(&doc.nodes, kind) {
                view = view.child(div().text_xl().child(title)).child(self.owner(kind, &data, cx));
            }
        }
        view.into_any_element()
    }
}

fn notice(error: Option<&str>) -> AnyElement {
    let state = match error {
        Some(message) => empty_state("Document Unavailable", message.to_owned()),
        None => empty_state("Loading Document", String::new()),
    };
    div().size_full().flex().items_center().justify_center().child(state).into_any_element()
}

fn local_offset(seconds: i64) -> time::UtcOffset {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(seconds, 0)
        .single()
        .and_then(|t| time::UtcOffset::from_whole_seconds(t.offset().local_minus_utc()).ok())
        .unwrap_or(time::UtcOffset::UTC)
}

fn contains(nodes: &[Node<'_>], kind: DocumentCardKind) -> bool {
    nodes.iter().any(|node| match node {
        Node::Section { children, .. } | Node::Grid { children, .. } => contains(children, kind),
        Node::Card { source, .. } => matches!(source.body.as_ref().and_then(|b|b.kind.as_ref()),Some(Body::Owner(o)) if o.kind()==kind),
    })
}
