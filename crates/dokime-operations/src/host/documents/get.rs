/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Documents Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::{BTreeMap, BTreeSet};

// Third Party Imports
use harmos_protocol::model::History;
use harmos_protocol::model::Position;
use harmos_protocol::model::ReadCut;
use harmos_protocol::model::ResourceRevision;
use prost::Message;

// Local Imports
use crate::host::documents::{
    current::{self, Run},
    expansion, plot,
};
use crate::host::storage::administration;
use crate::host::{self, Context, paging, views};
use crate::{Error, Result};
use dokime_protocol::host::DocumentBinding;
use dokime_protocol::host::DocumentBindingResult;
use dokime_protocol::host::DocumentCard;
use dokime_protocol::host::DocumentCardBody;
use dokime_protocol::host::DocumentCardFailure;
use dokime_protocol::host::DocumentCardKind;
use dokime_protocol::host::DocumentCompletion;
use dokime_protocol::host::DocumentEvidenceCut;
use dokime_protocol::host::DocumentFrame;
use dokime_protocol::host::DocumentFrameFrame;
use dokime_protocol::host::DocumentFrontiers;
use dokime_protocol::host::DocumentGrid;
use dokime_protocol::host::DocumentHeader;
use dokime_protocol::host::DocumentLayoutNode;
use dokime_protocol::host::DocumentLayoutNodeNode;
use dokime_protocol::host::DocumentOwnerReference;
use dokime_protocol::host::DocumentPlacement;
use dokime_protocol::host::DocumentPlotDefinition;
use dokime_protocol::host::DocumentSection;
use dokime_protocol::host::DocumentSectionIdentity;
use dokime_protocol::host::DocumentSpan;
use dokime_protocol::host::DocumentSummary;
use dokime_protocol::host::DocumentSummaryGroup;
use dokime_protocol::host::DocumentSummaryGroupDefinition;
use dokime_protocol::host::DocumentSummaryTile;
use dokime_protocol::host::DocumentSummaryTileDefinition;
use dokime_protocol::host::DocumentTable;
use dokime_protocol::host::DocumentTableRow;
use dokime_protocol::host::DocumentTelemetryCut;
use dokime_protocol::host::DocumentsGetRequest;
use dokime_protocol::host::DocumentsGetResponse;
use dokime_protocol::host::document_binding_result;
use dokime_protocol::host::document_card_body;
use dokime_protocol::host::document_frame_frame;
use dokime_protocol::host::document_layout_node_node;
use dokime_protocol::host::plots::PlotSettingsValue;
use dokime_protocol::model::Card;
use dokime_protocol::model::Document;
use dokime_protocol::model::Downsample;
use dokime_protocol::model::EvidenceCard;
use dokime_protocol::model::EvidenceScope;
use dokime_protocol::model::Section;
use dokime_protocol::model::SummaryTile;
use dokime_protocol::model::card;
use dokime_protocol::model::duplicate_card;
use dokime_protocol::model::for_each_leaf_mut;
use dokime_protocol::model::retain_leaves;
use dokime_protocol::model::{Metadata, PlotFilter, PlotKind};
use dokime_storage::persisted::Scope;
use dokime_storage::{Execution, ExecutionCut, ExecutionState, Store};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Documents/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone, PartialEq, Message)]
struct SavedRun {
    #[prost(message, required, tag = "1")]
    execution: Execution,
    #[prost(uint32, tag = "2")]
    state: u32,
    #[prost(bytes = "vec", tag = "3")]
    seal: Vec<u8>,
    #[prost(uint64, tag = "4")]
    frontier: u64,
    #[prost(string, tag = "5")]
    label: String,
}

#[derive(Clone, PartialEq, Message)]
struct DocumentRead {
    #[prost(message, optional, tag = "1")]
    document: Option<Document>,

    #[prost(message, repeated, tag = "2")]
    runs: Vec<SavedRun>,

    #[prost(btree_map = "string, message", tag = "3")]
    scopes: BTreeMap<String, EvidenceScope>,

    #[prost(btree_map = "string, message", tag = "7")]
    preferences: BTreeMap<String, PlotSettingsValue>,

    #[prost(string, tag = "8")]
    backend_id: String,

    #[prost(string, tag = "9")]
    process_epoch: String,

    #[prost(bool, tag = "10")]
    cacheable: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl From<Run> for SavedRun {
    fn from(run: Run) -> Self {
        let ExecutionCut { execution, state, seal, frontier } = run.cut;
        Self {
            execution,
            state: state as u32,
            seal,
            frontier,
            label: run.label,
        }
    }
}

impl SavedRun {
    fn restore(self) -> Result<Run> {
        let state = match self.state {
            0 => ExecutionState::Open,
            1 => ExecutionState::Closed,
            2 => ExecutionState::Sealed,
            _ => return Err(Error::Precondition("Get Document: Resynchronize Its Execution State".into())),
        };
        Ok(Run {
            cut: ExecutionCut {
                execution: self.execution,
                state,
                seal: self.seal,
                frontier: self.frontier,
            },
            label: self.label,
        })
    }
}

/* === Public Functions === */

#[tracing::instrument(level = "debug", name = "document.operation", skip_all)]
pub async fn handle(context: &Context, request: DocumentsGetRequest) -> Result<DocumentsGetResponse> {
    host::complete(
        ID,
        context.settings.read_timeout,
        Box::pin(async {
            if !request.page_token.is_empty() && request.at.is_none() {
                return Err(Error::Invalid("Get Document: Continue with the Returned Cut".into()));
            }
            let scope = request.scope.as_ref().ok_or_else(|| Error::Invalid("Get Document: Select Its Execution or Cycle".into()))?;
            let mut selection = request.clone();
            selection.at = None;
            selection.page_token.clear();
            selection.max_bytes = 0;
            selection.max_frames = 0;
            selection.structure_only = false;
            selection.card_ids.clear();
            let key = format!("document-read/{}", views::hex(&paging::bytes(&selection)));
            let owner = if scope.execution_id.is_empty() {
                Scope::Cycle(&scope.cycle_id).identifier()?
            } else {
                Scope::Execution(&scope.execution_id).identifier()?
            };
            let (saved, cut) = views::read(context, owner, &key, request.at.as_ref(), async {
                let (reader, _cancellation) = context.host.store().read_session()?;
                prepare_read(context, scope, &reader, None).await
            })
            .await?;
            let (reader, _cancellation) = context.host.store().read_session()?;
            let saved = response_prepared(&request, saved, &reader)?;
            let mut page_cut = cut.clone();
            let mut selection = request.clone();
            selection.at = None;
            selection.page_token.clear();
            selection.max_bytes = 0;
            selection.max_frames = 0;
            page_cut.revisions.push(ResourceRevision {
                name: "document-selection".into(),
                revision: paging::bytes(&selection),
            });
            let start = views::offset(&request.page_token, &page_cut)?;
            if start > saved.frames.len() {
                return Err(Error::Invalid("Get Document: Continue Within the Returned Frame Sequence".into()));
            }
            let maximum = if request.max_bytes == 0 {
                context.settings.message_bytes
            } else {
                usize::try_from(request.max_bytes).unwrap_or(usize::MAX).min(context.settings.message_bytes)
            };
            let total = saved.frames.len();
            let mut reply = DocumentsGetResponse {
                resolved_at: Some(cut.clone()),
                ..Default::default()
            };
            for (offset, frame) in saved.frames.into_iter().enumerate().skip(start) {
                reply.frames.push(frame);
                reply.next_page_token = if offset + 1 < total { views::token(offset + 1, &page_cut) } else { String::new() };
                if reply.encoded_len() > maximum {
                    reply.frames.pop();
                    if reply.frames.is_empty() {
                        return Err(Error::Bound("Get Document: Split This Frame to Fit the Reply Byte Bound".into()));
                    }
                    reply.next_page_token = views::token(offset, &page_cut);
                    break;
                }
                let frames = if request.max_frames == 0 {
                    context.settings.page_items
                } else {
                    (request.max_frames as usize).min(context.settings.page_items)
                };
                if reply.frames.len() == frames {
                    break;
                }
            }
            Ok(reply)
        }),
    )
    .await
}

/// Capture the Document at the Report's Sealed Cuts.
pub(crate) async fn response_at(
    context: &Context, scope: dokime_protocol::host::DocumentScope, fixed: &[ExecutionCut], reader: &Store,
) -> Result<DocumentsGetResponse> {
    let saved = prepare_read(context, &scope, reader, Some(fixed)).await?;
    response_prepared(&DocumentsGetRequest { scope: Some(scope), ..Default::default() }, saved, reader)
}

/* === Private Functions === */

async fn prepare_read(
    context: &Context, scope: &dokime_protocol::host::DocumentScope, reader: &Store, fixed: Option<&[ExecutionCut]>,
) -> Result<DocumentRead> {
    let expanded = current::current_document(context, scope, reader, fixed).await?;
    let mut preferences = BTreeMap::new();
    let mut sections = expanded.document.sections.iter().collect::<Vec<_>>();
    while let Some(section) = sections.pop() {
        for card in section.leaf_cards() {
            let Some(card::Body::Plot(plot)) = &card.body else { continue };
            let plot_id = plot.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
            if preferences.contains_key(plot_id) {
                continue;
            }
            let key = host::plots::settings::key(scope, plot_id);
            let initial = PlotSettingsValue {
                display_points: None,
                downsample: Downsample::Auto as i32,
                traces: Vec::new(),
            }
            .encode_to_vec();
            let saved = administration::read(context, &key, &initial, None).await?;
            preferences.insert(plot_id.to_owned(), PlotSettingsValue::decode(saved.payload.as_slice())?);
        }
        sections.extend(section.sections.iter());
    }
    let identity = context.host.identity();
    Ok(DocumentRead {
        document: Some(expanded.document),
        runs: expanded.runs.into_iter().map(Into::into).collect(),
        scopes: expanded.scopes,
        preferences,
        backend_id: identity.backend_id,
        process_epoch: identity.epoch,
        cacheable: expanded.cacheable,
    })
}

pub(super) fn prepare_document(
    document: Document, fixed: &[&ExecutionCut], reader: &Store, page_items: usize,
) -> Result<expansion::Expansion> {
    let mut expanded = expansion::expand(reader, fixed, &document, 0, page_items)?;
    while let Some(next) = expanded.next {
        let page = expansion::expand(reader, fixed, &document, next, page_items)?;
        merge_sections(&mut expanded.document.sections, page.document.sections)?;
        expanded.next = page.next;
    }
    let mut plots = BTreeSet::new();
    let mut sections = expanded.document.sections.iter_mut().rev().collect::<Vec<_>>();
    while let Some(section) = sections.pop() {
        for_each_leaf_mut(&mut section.cards, &mut |card| {
            let Some(card::Body::Plot(plot)) = &mut card.body else { return };
            let id = &mut plot.metadata.get_or_insert_default().identifier;
            if !plots.insert(id.clone()) {
                let card_id = &card.metadata.as_ref().unwrap().identifier;
                *id = (1..).map(|n| format!("{id}/{card_id}-{n}")).find(|candidate| plots.insert(candidate.clone())).unwrap();
            }
        });
        sections.extend(section.sections.iter_mut().rev());
    }
    Ok(expanded)
}

fn response_prepared(request: &DocumentsGetRequest, saved: DocumentRead, reader: &Store) -> Result<DocumentsGetResponse> {
    let runs = saved.runs.into_iter().map(SavedRun::restore).collect::<Result<Vec<_>>>()?;
    let scope = request.scope.as_ref().ok_or_else(|| Error::Invalid("Get Document: Select Its Execution or Cycle".into()))?;
    if runs.iter().any(|run| run.cut.execution.cycle != scope.cycle_id)
        || !scope.execution_id.is_empty() && (runs.len() != 1 || runs[0].cut.execution.identifier != scope.execution_id)
    {
        return Err(Error::Invalid("Get Document: Keep the Evidence Cut Within Its Selected Scope".into()));
    }
    let mut document = saved.document.ok_or_else(|| Error::Precondition("Get Document: Resynchronize Its Declaration".into()))?;
    let duplicates = distinct_cards(&mut document);
    if !request.card_ids.is_empty() {
        select_cards(&mut document, &request.card_ids)?;
    }
    let evidence_scope = current::evidence_scope(scope);
    let frontier = runs.iter().map(|run| run.cut.frontier).max().unwrap_or_default();
    let telemetry = DocumentTelemetryCut {
        store: saved.backend_id,
        epoch: if scope.execution_id.is_empty() { format!("cycle:{}", scope.cycle_id) } else { scope.execution_id.clone() },
        position: frontier,
    };
    let document_id = document
        .metadata
        .as_ref()
        .map(|metadata| metadata.identifier.clone())
        .filter(|id| !id.is_empty())
        .ok_or_else(|| Error::Invalid("Get Document: Give the Document an Identity".into()))?;
    let mut frames = vec![frame(document_frame_frame::Kind::Header(DocumentHeader {
        document_id,
        metadata: document.metadata.clone(),
        scope: Some(evidence_scope.clone()),
        frontiers: Some(DocumentFrontiers {
            process_epoch: saved.process_epoch,
            state_revision: frontier,
            telemetry: Some(telemetry.clone()),
            evidence: Some(telemetry.clone()),
            ..Default::default()
        }),
    }))];
    let mut layout = Vec::new();
    let mut cards = Vec::new();
    let mut sections = document.sections.iter().rev().map(|section| (None, section)).collect::<Vec<_>>();
    let mut ordinal = 0;
    let mut section_count = 0;
    while let Some((parent, section)) = sections.pop() {
        let section_ordinal = ordinal;
        let node_id = section.metadata.as_ref().map_or(format!("section-{ordinal}"), |metadata| metadata.identifier.clone());
        let mut metadata = section.metadata.clone().unwrap_or_default();
        metadata.identifier = node_id.clone();
        frames.push(frame(document_frame_frame::Kind::SectionIdentity(DocumentSectionIdentity {
            node_id: node_id.clone(),
            metadata: Some(metadata.clone()),
            unavailable: None,
        })));
        layout.push(frame(document_frame_frame::Kind::LayoutNode(DocumentLayoutNode {
            ordinal,
            parent_ordinal: parent,
            node: Some(DocumentLayoutNodeNode {
                kind: Some(document_layout_node_node::Kind::Section(DocumentSection {
                    node_id,
                    metadata: Some(metadata),
                    repeat: None,
                    collapsed: section.collapsed,
                })),
            }),
        })));
        ordinal += 1;
        section_count += 1;
        let mut placements = section.cards.iter().rev().map(|card| (section_ordinal, card)).collect::<Vec<_>>();
        while let Some((parent, card)) = placements.pop() {
            let placement = card.layout.unwrap_or_default();
            // An Undeclared Layout Leaves Both Spans Absent So Clients Use Full Width.
            let column_span = (placement.columns > 0).then(|| DocumentSpan {
                base: placement.columns,
                ..Default::default()
            });
            if let Some(card::Body::Arrangement(arrangement)) = &card.body {
                layout.push(frame(document_frame_frame::Kind::LayoutNode(DocumentLayoutNode {
                    ordinal,
                    parent_ordinal: Some(parent),
                    node: Some(DocumentLayoutNodeNode {
                        kind: Some(document_layout_node_node::Kind::Grid(DocumentGrid {
                            node_id: format!("layout-{ordinal}"),
                            widths: arrangement.widths.clone(),
                            column_span,
                            row_span: placement.rows,
                            order: placement.order,
                        })),
                    }),
                })));
                placements.extend(arrangement.cards.iter().rev().map(|child| (ordinal, child)));
                ordinal += 1;
                continue;
            }
            let metadata = card.metadata.clone().unwrap_or_default();
            let id = metadata.identifier.clone();
            let card_scope = saved.scopes.get(&id).unwrap_or(&evidence_scope);
            let selected = runs
                .iter()
                .filter(|run| {
                    card_scope.execution_id.as_ref().is_none_or(|id| *id == run.cut.execution.identifier)
                        && card_scope.template_id.as_deref().is_none_or(|id| run.cut.execution.template() == Some(id))
                })
                .collect::<Vec<_>>();
            let body = match card.body.as_ref() {
                Some(card::Body::Markdown(value)) => document_card_body::Kind::Markdown(value.clone()),
                Some(card::Body::Table(table)) => document_card_body::Kind::Table(DocumentTable { row_count: table.rows.len() as u64 }),
                Some(card::Body::Summary(_)) => document_card_body::Kind::Summary(DocumentSummary { group_count: selected.len() as u64 }),
                Some(card::Body::Plot(plot)) => document_card_body::Kind::Owner(DocumentOwnerReference {
                    kind: DocumentCardKind::Plot as i32,
                    plot_id: plot.metadata.as_ref().map(|metadata| metadata.identifier.clone()),
                    ..Default::default()
                }),
                Some(card::Body::Evidence(kind)) => match evidence_kind(*kind) {
                    Some(kind) => document_card_body::Kind::Owner(DocumentOwnerReference { kind: kind as i32, ..Default::default() }),
                    None => continue,
                },
                // Layouts Became Grid Nodes Above.
                Some(card::Body::Arrangement(_)) | None => return Err(Error::Invalid("Get Document: Supply Each Card's Body".into())),
            };
            frames.push(frame(document_frame_frame::Kind::Card(DocumentCard {
                metadata: Some(metadata.clone()),
                body: Some(DocumentCardBody { kind: Some(body) }),
                scope: Some(card_scope.clone()),
                filters: filters(card),
            })));
            layout.push(frame(document_frame_frame::Kind::LayoutNode(DocumentLayoutNode {
                ordinal,
                parent_ordinal: Some(parent),
                node: Some(DocumentLayoutNodeNode {
                    kind: Some(document_layout_node_node::Kind::Placement(DocumentPlacement {
                        card_id: id.clone(),
                        column_span,
                        row_span: placement.rows,
                        order: placement.order,
                        ..Default::default()
                    })),
                }),
            })));
            ordinal += 1;
            cards.push((id, metadata, card, card_scope, selected));
        }
        sections.extend(section.sections.iter().rev().map(|child| (Some(section_ordinal), child)));
    }
    let group_metadata = |run: &Run| Metadata::new(&run.cut.execution.identifier, &run.label);
    // Define All Summary Sources Before Binding or Layout.
    for (id, _, card, _, selected) in &cards {
        if let Some(card::Body::Summary(summary)) = &card.body
            && !duplicates.contains_key(id)
        {
            for (group, run) in selected.iter().enumerate() {
                frames.push(frame(document_frame_frame::Kind::GroupDefinition(DocumentSummaryGroupDefinition {
                    card_id: id.clone(),
                    ordinal: group as u64,
                    metadata: Some(group_metadata(run)),
                    tile_count: summary.tiles.len() as u64,
                })));
                for (ordinal, tile) in summary.tiles.iter().enumerate() {
                    frames.push(frame(document_frame_frame::Kind::TileDefinition(DocumentSummaryTileDefinition {
                        card_id: id.clone(),
                        group_ordinal: group as u64,
                        ordinal: ordinal as u64,
                        metadata: tile.metadata.clone(),
                        value: tile.value.clone(),
                        filters: filters(card),
                        unit: Some(tile_unit(reader, run, tile)?),
                        ..Default::default()
                    })));
                }
            }
        }
    }
    for (id, metadata, ..) in &cards {
        let result = document_binding_result::Kind::Pending(true);
        frames.push(frame(document_frame_frame::Kind::Binding(DocumentBinding {
            source_id: id.clone(),
            metadata: Some(metadata.clone()),
            result: Some(DocumentBindingResult { kind: Some(result) }),
        })));
    }
    frames.extend(layout);
    let mut completion = DocumentCompletion {
        card_count: cards.len() as u64,
        binding_count: cards.len() as u64,
        layout_node_count: ordinal,
        section_count,
        partial: request.structure_only || !request.card_ids.is_empty(),
        ..Default::default()
    };
    completion.frame_count = frames.len() as u64 + 1;
    frames.push(frame(document_frame_frame::Kind::StructureComplete(completion)));
    frames.push(frame(document_frame_frame::Kind::EvidenceCut(DocumentEvidenceCut {
        cut: Some(telemetry),
        telemetry: true,
        cacheable: saved.cacheable,
    })));
    if !request.structure_only {
        for (id, metadata, card, card_scope, selected) in cards {
            if !request.card_ids.is_empty() && !request.card_ids.contains(&id) {
                continue;
            }
            if let Some(message) = duplicates.get(&id) {
                frames.push(frame(document_frame_frame::Kind::Binding(DocumentBinding {
                    source_id: id.clone(),
                    metadata: Some(metadata),
                    result: Some(DocumentBindingResult {
                        kind: Some(document_binding_result::Kind::Failure(DocumentCardFailure {
                            code: "duplicate_card_identity".into(),
                            message: message.clone(),
                            budget: None,
                        })),
                    }),
                })));
                frames.push(frame(document_frame_frame::Kind::CardComplete(id)));
                continue;
            }
            let mut binding = document_binding_result::Kind::Literal(true);
            match &card.body {
                Some(card::Body::Table(table)) => {
                    for (ordinal, row) in table.rows.iter().enumerate() {
                        frames.push(frame(document_frame_frame::Kind::TableRow(DocumentTableRow {
                            card_id: id.clone(),
                            ordinal: ordinal as u64,
                            values: Some(row.clone()),
                        })));
                    }
                }
                Some(card::Body::Summary(summary)) => {
                    frames.push(frame(document_frame_frame::Kind::Binding(DocumentBinding {
                        source_id: id.clone(),
                        metadata: Some(metadata.clone()),
                        result: Some(DocumentBindingResult {
                            kind: Some(document_binding_result::Kind::Summary(DocumentSummary { group_count: selected.len() as u64 })),
                        }),
                    })));
                    for (group, run) in selected.iter().enumerate() {
                        frames.push(frame(document_frame_frame::Kind::SummaryGroup(DocumentSummaryGroup {
                            card_id: id.clone(),
                            ordinal: group as u64,
                            metadata: Some(group_metadata(run)),
                            tile_count: summary.tiles.len() as u64,
                        })));
                        for (ordinal, tile) in summary.tiles.iter().enumerate() {
                            let expression = tile
                                .value
                                .as_ref()
                                .ok_or_else(|| Error::Invalid("Get Document Summary: Supply Each Tile's Expression".into()))?;
                            let result = reader.document_value_filtered(&run.cut, expression, &filters(card));
                            let (value, unavailable) = match result {
                                Ok(value) => (Some(value), None),
                                Err(error) => (None, Some(error.to_string())),
                            };
                            frames.push(frame(document_frame_frame::Kind::SummaryTile(DocumentSummaryTile {
                                card_id: id.clone(),
                                group_ordinal: group as u64,
                                ordinal: ordinal as u64,
                                metadata: tile.metadata.clone(),
                                value,
                                unavailable,
                                unit: Some(tile_unit(reader, run, tile)?),
                                ..Default::default()
                            })));
                        }
                    }
                }
                Some(card::Body::Plot(plot)) => {
                    let plot_id = plot.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
                    let preferences = saved
                        .preferences
                        .get(plot_id)
                        .ok_or_else(|| Error::Precondition("Get Document: Resynchronize Its Plot Settings".into()))?;
                    let prepared = (|| -> Result<DocumentPlotDefinition> {
                        let mut plot = plot.clone();
                        plot.filters.extend(card.filters.clone());
                        let fixed = &selected.last().ok_or_else(|| Error::Invalid("Get Document Plot: Select a Run".into()))?.cut;
                        let catalog = reader.frozen_catalog(&fixed.execution.catalog)?;
                        catalog.describe(fixed.execution.template(), &mut plot);
                        let document_traces = plot.traces.clone();
                        if !preferences.traces.is_empty() {
                            plot.traces = preferences.traces.clone();
                            catalog.describe(fixed.execution.template(), &mut plot);
                        }
                        let positions = selected
                            .iter()
                            .map(|run| Position {
                                history: Some(History {
                                    store: reader.identity().into(),
                                    epoch: run.cut.execution.identifier.clone(),
                                }),
                                sequence: run.cut.frontier,
                            })
                            .collect();
                        let runs = selected;
                        let mut selected = plot::request(&plot, card_scope.clone())?;
                        if let Some(points) = preferences.display_points {
                            selected.max_points = Some(u64::from(points));
                        }
                        if preferences.downsample != Downsample::Auto as i32 {
                            selected.technique = preferences.downsample;
                        }
                        selected.at = Some(ReadCut { positions, revisions: Vec::new() });
                        let mut presentation = plot::presentation(reader, &runs, &plot)?;
                        if card_scope.execution_id.is_none() {
                            selected.series_by = Some("Run".into());
                            if plot.kind == PlotKind::TimeSeries as i32 {
                                presentation.x_axis = dokime_protocol::host::PlotAxisKind::Elapsed as i32;
                                presentation.x_axis_unit = Some("s".into());
                            }
                        } else if plot.kind == PlotKind::TimeSeries as i32 {
                            presentation.x_axis = dokime_protocol::host::PlotAxisKind::WallTime as i32;
                        }
                        Ok(DocumentPlotDefinition {
                            trace_choices: plot::trace_choices(reader, fixed, &plot)?,
                            request: Some(selected),
                            presentation: Some(presentation),
                            metadata: plot.metadata.clone(),
                            traces: plot.traces,
                            document_traces,
                        })
                    })();
                    binding = match prepared {
                        Ok(plot) => document_binding_result::Kind::Plot(plot),
                        Err(error) => document_binding_result::Kind::Failure(DocumentCardFailure {
                            code: "plot_binding_failed".into(),
                            message: format!("Get Document Plot: {error}"),
                            budget: None,
                        }),
                    };
                }
                Some(card::Body::Evidence(_)) if !card.filters.is_empty() => {
                    binding = document_binding_result::Kind::Failure(DocumentCardFailure {
                        code: "evidence_filters_unserved".into(),
                        message: "Get Document Evidence Card: Clear Unsupported Filters".into(),
                        budget: None,
                    })
                }
                _ => (),
            }
            if !matches!(card.body, Some(card::Body::Summary(_))) {
                frames.push(frame(document_frame_frame::Kind::Binding(DocumentBinding {
                    source_id: id.clone(),
                    metadata: Some(metadata),
                    result: Some(DocumentBindingResult { kind: Some(binding) }),
                })));
            }
            frames.push(frame(document_frame_frame::Kind::CardComplete(id)));
        }
    }
    completion.frame_count = frames.len() as u64 + 1;
    frames.push(frame(document_frame_frame::Kind::Completion(completion)));
    Ok(DocumentsGetResponse { frames, ..Default::default() })
}

/// Gives Every Card an Identity Before Selection: an Unnamed Card Takes Its Position, and a Card Whose Identity an
/// Earlier Card Already Claims Takes a Positional One and a Failure Naming Both, So One Bad Card Never Hides the Rest.
fn distinct_cards(document: &mut Document) -> BTreeMap<String, String> {
    let mut claimed = BTreeMap::<String, String>::new();
    let mut duplicates = BTreeMap::new();
    let mut ordinal = 0;
    let mut sections = document.sections.iter_mut().rev().collect::<Vec<_>>();
    while let Some(Section { metadata, cards, sections: children, .. }) = sections.pop() {
        let section_ordinal = ordinal;
        let label = metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default();
        // Layouts Take Ordinals Too, Matching the Layout Nodes `response_prepared` Numbers.
        ordinal += 1 + cards.iter().map(node_count).sum::<usize>();
        let mut index = 0;
        for_each_leaf_mut(cards, &mut |card| {
            let metadata = card.metadata.get_or_insert_default();
            let position = format!("card-{section_ordinal}-{index}");
            if metadata.identifier.is_empty() {
                metadata.identifier = position.clone();
            }
            if let Some(first) = claimed.get(&metadata.identifier) {
                let message = duplicate_card(metadata, first, &label);
                metadata.identifier = std::iter::once(position.clone())
                    .chain((1..).map(|n| format!("{position}-{n}")))
                    .find(|id| !claimed.contains_key(id))
                    .unwrap_or(position);
                duplicates.insert(metadata.identifier.clone(), message);
            }
            claimed.insert(metadata.identifier.clone(), label.clone());
            index += 1;
        });
        sections.extend(children.iter_mut().rev());
    }
    duplicates
}

/// One Layout Node per Card, Plus One per Layout.
fn node_count(card: &Card) -> usize {
    1 + card.arranged().iter().map(node_count).sum::<usize>()
}

fn select_cards(document: &mut Document, card_ids: &[String]) -> Result<()> {
    let mut found = BTreeSet::new();
    select_sections(&mut document.sections, card_ids, &mut found);
    if card_ids.iter().any(|id| !found.contains(id)) {
        return Err(Error::Invalid("Get Document: Select Card IDs from This Document".into()));
    }
    Ok(())
}

fn select_sections(sections: &mut Vec<Section>, card_ids: &[String], found: &mut BTreeSet<String>) {
    sections.retain_mut(|section| {
        retain_leaves(&mut section.cards, &mut |card| {
            let id = card.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
            if card_ids.iter().any(|selected| selected == id) {
                found.insert(id.to_owned());
                return true;
            }
            false
        });
        select_sections(&mut section.sections, card_ids, found);
        !section.cards.is_empty() || !section.sections.is_empty()
    });
}

fn merge_sections(target: &mut Vec<Section>, sections: Vec<Section>) -> Result<()> {
    for section in sections {
        let id = section
            .metadata
            .as_ref()
            .map(|metadata| metadata.identifier.as_str())
            .ok_or_else(|| Error::Invalid("Get Document: Expand Named Sections".into()))?;
        if let Some(existing) =
            target.iter_mut().find(|existing| existing.metadata.as_ref().is_some_and(|metadata| metadata.identifier == id))
        {
            if !section.cards.is_empty() {
                if !existing.cards.is_empty() {
                    return Err(Error::Invalid("Get Document: Expand Every Card Exactly Once".into()));
                }
                existing.cards = section.cards;
            }
            merge_sections(&mut existing.sections, section.sections)?;
        } else {
            target.push(section);
        }
    }
    Ok(())
}
fn frame(kind: document_frame_frame::Kind) -> DocumentFrame {
    DocumentFrame {
        frame: Some(DocumentFrameFrame { kind: Some(kind) }),
    }
}
/// The Tile's Own Unit, or the One Its Value's Field Declares.
fn tile_unit(reader: &Store, run: &Run, tile: &SummaryTile) -> Result<String> {
    if !tile.unit.is_empty() {
        return Ok(tile.unit.clone());
    }
    let catalog = reader.frozen_catalog(&run.cut.execution.catalog)?;
    Ok(tile.value.as_ref().map(|value| catalog.unit(run.cut.execution.template(), value)).unwrap_or_default())
}

fn filters(card: &Card) -> Vec<PlotFilter> {
    card.filters
        .iter()
        .map(|filter| PlotFilter {
            expression: filter.expression.clone(),
            operator: filter.operator,
            value: filter.value.clone(),
        })
        .collect()
}
/// The Evidence a Card Shows; None for the Steps, Criteria and Notes Cards of Older Runs, Which the App Shows by Itself.
fn evidence_kind(kind: i32) -> Option<DocumentCardKind> {
    match EvidenceCard::try_from(kind).ok()? {
        EvidenceCard::Traceability => Some(DocumentCardKind::Traceability),
        EvidenceCard::Records => Some(DocumentCardKind::Records),
        EvidenceCard::Artifacts => Some(DocumentCardKind::Artifacts),
        EvidenceCard::Media => Some(DocumentCardKind::Media),
        EvidenceCard::Unspecified => None,
    }
}

/* === Tests === */

crate::native::unary!(DocumentsGetRequest, DocumentsGetResponse, context, "dokime.host.v1", "Documents", "Get");

#[cfg(test)]
mod tests {
    use super::{DocumentRead, current, prepare_document, response_prepared};
    use crate::Error;
    use dokime_protocol::host::plots::PlotSettingsValue;
    use dokime_protocol::host::{
        DocumentFrame, DocumentScope, DocumentsGetRequest, DocumentsGetResponse, document_binding_result, document_frame_frame,
        document_layout_node_node,
    };
    use dokime_protocol::model::{
        Aggregate, AggregateExpression, ArithmeticExpression, ArithmeticOperator, Card, DataExpression, Document, Downsample,
        FieldReference, Import, Layout, Metadata, Origin, Plot, PlotKind, Section, Summary, SummaryTile, Table, TableRow, Trace, TraceAxis,
        Value, card, data_expression, origin, value,
    };
    use dokime_storage::{Evidence, Execution, Sample, Store};
    use harmos_protocol::model::{Declarations, StreamDeclaration};
    use prost::Message;
    use prost_types::{
        DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet,
        field_descriptor_proto::{Label, Type},
    };
    use std::collections::{BTreeMap, HashMap};

    #[derive(Clone, PartialEq, Message)]
    struct Row {
        #[prost(uint64, tag = "1")]
        value: u64,
    }

    async fn fixture() -> ((tempfile::TempDir, dokime_storage::Attached), Store, DocumentRead, DocumentsGetRequest) {
        let root = tempfile::tempdir().unwrap();
        let (store, attached) = Store::open_attached(root.path()).await.unwrap();
        store
            .create(&Execution {
                identifier: "execution".into(),
                cycle: "cycle".into(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::Import(Import::default())),
                }),
                catalog: Declarations {
                    types: Some(FileDescriptorSet {
                        file: vec![FileDescriptorProto {
                            name: Some("document.proto".into()),
                            package: Some("document".into()),
                            syntax: Some("proto3".into()),
                            message_type: vec![DescriptorProto {
                                name: Some("Row".into()),
                                field: vec![FieldDescriptorProto {
                                    name: Some("ac_voltage_rms".into()),
                                    number: Some(1),
                                    label: Some(Label::Optional as i32),
                                    r#type: Some(Type::Uint64 as i32),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            }],
                            ..Default::default()
                        }],
                    }),
                    streams: vec![StreamDeclaration {
                        id: "readings".into(),
                        row: "document.Row".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }
                .encode_to_vec(),
                ..Default::default()
            })
            .unwrap();
        store.open_stream("execution", "readings").unwrap();
        store
            .append(
                "execution",
                Evidence {
                    kind: "step:start".into(),
                    step: "measure".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        store
            .append_samples(
                "execution",
                &[Sample {
                    stream: "readings".into(),
                    source_ns: 10,
                    row: Row { value: u64::MAX }.encode_to_vec(),
                    ..Default::default()
                }],
            )
            .await
            .unwrap();
        store
            .append(
                "execution",
                Evidence {
                    kind: "step:end".into(),
                    step: "measure".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let expression = DataExpression {
            kind: Some(data_expression::Kind::Stream(FieldReference {
                identifier: "readings".into(),
                field: "ac_voltage_rms".into(),
            })),
            ..Default::default()
        };
        let document = Document {
            metadata: Some(Metadata {
                identifier: "report".into(),
                ..Default::default()
            }),
            sections: vec![Section {
                metadata: Some(Metadata {
                    identifier: "results".into(),
                    ..Default::default()
                }),
                cards: vec![
                    Card {
                        metadata: Some(Metadata {
                            identifier: "table".into(),
                            ..Default::default()
                        }),
                        body: Some(card::Body::Table(Table {
                            rows: vec![TableRow {
                                cells: HashMap::from([(
                                    "value".into(),
                                    Value {
                                        kind: Some(value::Kind::Integer(i64::MIN)),
                                    },
                                )]),
                            }],
                        })),
                        ..Default::default()
                    },
                    Card {
                        metadata: Some(Metadata {
                            identifier: "summary".into(),
                            ..Default::default()
                        }),
                        body: Some(card::Body::Summary(Summary {
                            tiles: vec![SummaryTile {
                                metadata: Some(Metadata {
                                    identifier: "maximum".into(),
                                    ..Default::default()
                                }),
                                value: Some(DataExpression {
                                    kind: Some(data_expression::Kind::Aggregate(Box::new(AggregateExpression {
                                        input: Some(Box::new(expression.clone())),
                                        kind: Aggregate::Last as i32,
                                        ..Default::default()
                                    }))),
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }],
                        })),
                        ..Default::default()
                    },
                    Card {
                        metadata: Some(Metadata {
                            identifier: "plot".into(),
                            ..Default::default()
                        }),
                        body: Some(card::Body::Plot(Plot {
                            metadata: Some(Metadata {
                                identifier: "signal".into(),
                                ..Default::default()
                            }),
                            kind: PlotKind::TimeSeries as i32,
                            traces: vec![dokime_protocol::model::Trace {
                                y: Some(expression),
                                ..Default::default()
                            }],
                            ..Default::default()
                        })),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            }],
        };
        let fixed = store.cut("execution").unwrap();
        let expanded = prepare_document(document, &[&fixed], &store, 1).unwrap();
        let saved = DocumentRead {
            document: Some(expanded.document),
            runs: vec![super::Run { cut: fixed, label: String::new() }.into()],
            preferences: BTreeMap::from([(
                "signal".into(),
                PlotSettingsValue {
                    display_points: Some(128),
                    downsample: Downsample::Lttb as i32,
                    traces: Vec::new(),
                },
            )]),
            backend_id: store.identity().into(),
            process_epoch: "epoch".into(),
            ..Default::default()
        };
        let request = DocumentsGetRequest {
            scope: Some(DocumentScope {
                cycle_id: "cycle".into(),
                execution_id: "execution".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        ((root, attached), store, saved, request)
    }

    fn results(response: &DocumentsGetResponse, id: &str) -> Vec<DocumentFrame> {
        response
            .frames
            .iter()
            .filter(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(document_frame_frame::Kind::TableRow(row)) => row.card_id == id,
                Some(document_frame_frame::Kind::SummaryTile(tile)) => tile.card_id == id,
                Some(document_frame_frame::Kind::SummaryGroup(group)) => group.card_id == id,
                Some(document_frame_frame::Kind::Binding(binding)) => binding.source_id == id,
                Some(document_frame_frame::Kind::CardComplete(card)) => card == id,
                _ => false,
            })
            .cloned()
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cycle_document_merges_shared_cards_in_plan_order_at_each_runs_cut() {
        use document_frame_frame::Kind;
        use dokime_protocol::host::{PlannedCase, PlotAxisKind, plots::PlotWindow};
        use dokime_protocol::model::{PluginRun, Suite, Suites, TestCaseTemplate};
        let (_root, store, saved, _) = fixture().await;
        let mut shared = saved.document.unwrap();
        let child = shared.sections.pop().unwrap();
        shared.sections.push(Section {
            metadata: Some(Metadata::new("root", "Overview")),
            sections: vec![child, Section::default()],
            ..Default::default()
        });
        let scope = DocumentScope {
            cycle_id: "comparison".into(),
            ..Default::default()
        };
        let plan = [("first", "alpha"), ("second", "beta"), ("third", "beta")].map(|(case, template)| PlannedCase {
            case_id: case.into(),
            template_id: template.into(),
            ..Default::default()
        });
        let select = |scope: &DocumentScope| {
            current::cycle_document(scope, &store, &plan, &store.cycle_rows("comparison").unwrap(), None, 1).unwrap()
        };
        let fallback = select(&scope);
        assert_eq!(
            fallback.document.sections.iter().map(|section| section.metadata.as_ref().unwrap().label.as_str()).collect::<Vec<_>>(),
            ["Records", "Artifacts", "Media", "Traceability"]
        );
        for (index, (case, label)) in [(1, "Before"), (0, "Control"), (2, "After")].into_iter().enumerate() {
            let template = &plan[case].template_id;
            let id = format!("run-{index}");
            let mut catalog = Declarations::decode(saved.runs[0].execution.catalog.as_slice()).unwrap();
            catalog.sections.push(Default::default());
            let section = catalog.sections.last_mut().unwrap();
            section.r#type = "dokime.model.v1.Suites".into();
            section.payload = Suites {
                suites: vec![Suite {
                    templates: vec![TestCaseTemplate {
                        metadata: Some(Metadata::new(template, "Series")),
                        cycle_document: (index != 0).then(|| shared.clone()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
            }
            .encode_to_vec();
            let execution = Execution {
                identifier: id.clone(),
                cycle: scope.cycle_id.clone(),
                catalog: catalog.encode_to_vec(),
                origin: Some(Origin {
                    kind: Some(origin::Kind::PluginRun(PluginRun {
                        template: template.clone(),
                        plugin: "source".into(),
                        digest: vec![1],
                        started_at: Some(Default::default()),
                        test_case: Some(Default::default()),
                    })),
                }),
                ..Default::default()
            };
            store.bind_executions([(&execution, plan[case].case_id.as_str(), label)]).unwrap();
            store.open_stream(&id, "readings").unwrap();
            let samples = [0, 1].map(|sequence| Sample {
                stream: "readings".into(),
                sequence,
                source_ns: (100 * (index as i64 + 1) + sequence as i64) * 1_000_000_000,
                row: Row {
                    value: 10 * (index as u64 + 1) + sequence,
                }
                .encode_to_vec(),
                ..Default::default()
            });
            store.append_samples(&id, &samples).await.unwrap();
        }
        store.flush().await.unwrap();
        let case = select(&DocumentScope { case_id: "third".into(), ..scope.clone() });
        assert_eq!(case.runs.len(), 1);
        assert_eq!(case.runs[0].label, "After #3");
        assert_eq!(case.scopes["beta/plot"].case_id.as_deref(), Some("third"));
        let old_case = select(&DocumentScope {
            case_id: "second".into(),
            ..scope.clone()
        });
        assert_eq!(old_case.document, fallback.document);
        let selected = select(&scope);
        let rows = store.cycle_rows("comparison").unwrap();
        let admitted = current::cycle_document(&scope, &store, &[], &rows, None, 1).unwrap();
        assert_eq!(admitted.scopes, selected.scopes);
        let fixed = [store.cut("run-1").unwrap()];
        let captured = current::cycle_document(&scope, &store, &plan, &rows, Some(&fixed), 1).unwrap();
        assert_eq!(captured.runs.len(), 1);
        assert_eq!(captured.runs[0].label, "Control #2");
        assert!(captured.scopes.keys().all(|id| id.starts_with("alpha/")));
        let children = &selected.document.sections[0].sections;
        assert_eq!(children.len(), 3);
        let ids = children[0].cards.iter().map(|card| card.metadata.as_ref().unwrap().identifier.as_str()).collect::<Vec<_>>();
        assert_eq!(ids, ["alpha/table", "alpha/summary", "alpha/plot", "beta/table", "beta/summary", "beta/plot"]);
        let saved = DocumentRead {
            document: Some(selected.document),
            runs: selected.runs.into_iter().map(Into::into).collect(),
            scopes: selected.scopes,
            preferences: BTreeMap::from([
                ("alpha/signal".into(), PlotSettingsValue::default()),
                ("beta/signal".into(), PlotSettingsValue::default()),
            ]),
            ..Default::default()
        };
        let reply = response_prepared(&DocumentsGetRequest { scope: Some(scope), ..Default::default() }, saved, &store).unwrap();
        let mut groups = Vec::new();
        let mut definitions = Vec::new();
        let mut values = Vec::new();
        let mut plots = Vec::new();
        for frame in reply.frames {
            match frame.frame.unwrap().kind.unwrap() {
                Kind::SummaryGroup(group) if group.card_id == "beta/summary" => groups.push(group.metadata.unwrap()),
                Kind::GroupDefinition(group) if group.card_id == "beta/summary" => definitions.push(group.metadata.unwrap()),
                Kind::SummaryTile(tile) if tile.card_id == "beta/summary" => values.push(tile.value.unwrap().kind.unwrap()),
                Kind::Binding(binding) => match binding.result.unwrap().kind.unwrap() {
                    document_binding_result::Kind::Plot(plot) => {
                        let presentation = plot.presentation.unwrap();
                        assert_eq!(presentation.x_axis, PlotAxisKind::Elapsed as i32);
                        assert_eq!(presentation.x_axis_unit.as_deref(), Some("s"));
                        plots.push(plot.request.unwrap());
                    }
                    document_binding_result::Kind::Failure(error) => panic!("{}", error.message),
                    _ => (),
                },
                _ => (),
            }
        }
        assert_eq!(definitions, groups);
        assert_eq!(groups, [Metadata::new("run-0", "Before #1"), Metadata::new("run-2", "After #3")]);
        assert_eq!(values, [value::Kind::UnsignedInteger(11), value::Kind::UnsignedInteger(31)]);
        assert_eq!(plots.len(), 2);
        assert_eq!(plots[0].plot_id.as_deref(), Some("alpha/signal"));
        let mut request = plots.pop().unwrap();
        assert_eq!(request.plot_id.as_deref(), Some("beta/signal"));
        assert_eq!(request.at.as_ref().unwrap().positions.len(), 2);
        assert!(request.scope.as_ref().unwrap().execution_id.is_none());
        use crate::host::plots::snapshots::list::snapshots;
        let mut foreign = request.clone();
        foreign.at.as_mut().unwrap().positions[0].history.as_mut().unwrap().epoch = "run-1".into();
        assert!(matches!(snapshots(None, &store, vec![foreign], 100, 0, "epoch", None).await, Err(Error::Invalid(_))));
        let mut missing = store.metadata("run-2").unwrap().execution;
        missing.identifier = "without-readings".into();
        let mut catalog = Declarations::decode(missing.catalog.as_slice()).unwrap();
        catalog.streams.clear();
        missing.catalog = catalog.encode_to_vec();
        store.bind_executions([(&missing, "third", "Offline")]).unwrap();
        let mut zoom = request.clone();
        zoom.at = None;
        zoom.max_points = Some(11);
        zoom.viewport = Some(PlotWindow { from: 0.5, to: 1.0 });
        zoom.summary_window = Some(PlotWindow { from: 0.0, to: 0.25 });
        request.max_points = Some(20);
        let envelopes = snapshots(None, &store, vec![request.clone(), zoom], 100, 0, "epoch", None).await.unwrap();
        let limit = envelopes[0].encoded_len();
        assert!(matches!(snapshots(None, &store, vec![request], 100, 0, "epoch", Some(limit)).await, Err(Error::Bound(_))));
        assert_eq!(envelopes.len(), 2);
        assert!(envelopes[0].warnings.is_empty());
        assert!(envelopes[1].warnings.iter().any(|warning| warning.contains("Offline #4") && warning.contains("readings")));
        let full = envelopes[0].payload.as_ref().unwrap();
        assert_eq!(full.series.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["ac_voltage_rms/Before #1", "ac_voltage_rms/After #3"]);
        assert_eq!(full.frame.as_ref().unwrap().time, [0.0, 1.0]);
        assert_eq!(full.max_points, 20);
        assert_eq!(full.x_key, "elapsed_s");
        assert_eq!(
            full.series.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            ["ac_voltage_rms · Before #1", "ac_voltage_rms · After #3"]
        );
        let zoom = envelopes[1].payload.as_ref().unwrap();
        assert_eq!(zoom.max_points, 11);
        assert_eq!(zoom.frame.as_ref().unwrap().time, [1.0]);
        let table = zoom.statistics.as_ref().unwrap();
        assert_eq!(table.columns[0].id, "count");
        assert_eq!(table.rows.len(), 2);
        for (row, first) in table.rows.iter().zip([10, 30]) {
            assert_eq!(row.cells[0].value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(1)));
            assert_eq!(row.cells[1].value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(first)));
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn retained_card_results() {
        let (_root, store, saved, request) = fixture().await;
        let (reader, _cancellation) = store.read_session().unwrap();
        let full = response_prepared(&request, saved.clone(), &reader).unwrap();
        assert!(matches!(
            full.frames[0].frame.as_ref().and_then(|frame| frame.kind.as_ref()),
            Some(document_frame_frame::Kind::Header(header)) if header.document_id == "report"
        ));
        store
            .append(
                "execution",
                Evidence {
                    kind: "step:start".into(),
                    step: "later".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        store
            .append_samples(
                "execution",
                &[Sample {
                    stream: "readings".into(),
                    source_ns: 20,
                    row: Row { value: 1 }.encode_to_vec(),
                    ..Default::default()
                }],
            )
            .await
            .unwrap();
        store
            .append(
                "execution",
                Evidence {
                    kind: "step:end".into(),
                    step: "later".into(),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        for id in ["table", "summary", "plot"] {
            let retained = DocumentRead::decode(saved.encode_to_vec().as_slice()).unwrap();
            let selected = response_prepared(
                &DocumentsGetRequest {
                    card_ids: vec![id.into()],
                    ..request.clone()
                },
                retained,
                &reader,
            )
            .unwrap();
            assert_eq!(selected.frames.first(), full.frames.first());
            assert_eq!(results(&selected, id), results(&full, id));
            for other in ["table", "summary", "plot"].into_iter().filter(|other| *other != id) {
                assert!(results(&selected, other).is_empty());
            }
        }
        let Some(document_frame_frame::Kind::SummaryTile(tile)) =
            full.frames.iter().find_map(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(kind @ document_frame_frame::Kind::SummaryTile(_)) => Some(kind),
                _ => None,
            })
        else {
            panic!("summary result missing")
        };
        assert_eq!(tile.value.as_ref().unwrap().kind, Some(value::Kind::UnsignedInteger(u64::MAX)));
        assert!(full.frames.iter().any(|frame| matches!(frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()), Some(document_frame_frame::Kind::Binding(binding)) if matches!(binding.result.as_ref().and_then(|result| result.kind.as_ref()), Some(document_binding_result::Kind::Plot(_))))));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn repeated_plot_ids_keep_distinct_settings_and_frames() {
        let (_root, store, saved, _) = fixture().await;
        let mut document = saved.document.unwrap();
        let cards = &mut document.sections[0].cards;
        let mut second = cards[2].clone();
        second.metadata = Some(Metadata::new("second", "Second"));
        cards.push(second);
        let cut = store.cut("execution").unwrap();
        let expanded = prepare_document(document, &[&cut], &store, 1).unwrap();
        let ids = expanded.document.sections[0]
            .leaf_cards()
            .filter_map(|card| match &card.body {
                Some(card::Body::Plot(plot)) => Some(plot.metadata.as_ref().unwrap().identifier.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 2);
        assert_ne!(ids[0], ids[1]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn duplicate_cards_fail_alone() {
        let (_root, store, mut saved, request) = fixture().await;
        let section = &mut saved.document.as_mut().unwrap().sections[0];
        let mut duplicate = section.cards[0].clone();
        duplicate.metadata.as_mut().unwrap().label = "Readings".into();
        section.cards.push(duplicate);
        let full = response_prepared(&request, saved.clone(), &store).unwrap();
        assert!(results(&full, "table").iter().any(|frame| matches!(
            frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()),
            Some(document_frame_frame::Kind::TableRow(_))
        )));
        let duplicate = results(&full, "card-0-3");
        let failure = duplicate
            .iter()
            .find_map(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(document_frame_frame::Kind::Binding(binding)) => match binding.result.as_ref().and_then(|result| result.kind.as_ref())
                {
                    Some(document_binding_result::Kind::Failure(failure)) => Some(failure.clone()),
                    _ => None,
                },
                _ => None,
            })
            .expect("duplicate card failure");
        assert_eq!(failure.code, "duplicate_card_identity");
        assert!(failure.message.contains("\"Readings\"") && failure.message.contains("\"table\""), "{}", failure.message);
        assert!(!duplicate.iter().any(|frame| matches!(
            frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()),
            Some(document_frame_frame::Kind::TableRow(_))
        )));
        let selected = response_prepared(
            &DocumentsGetRequest {
                card_ids: vec!["card-0-3".into()],
                ..request
            },
            saved,
            &store,
        )
        .unwrap();
        assert_eq!(results(&selected, "card-0-3"), duplicate);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn collapsed_sections_reach_their_layout_node() {
        let (_root, store, mut saved, request) = fixture().await;
        saved.document.as_mut().unwrap().sections[0].collapsed = true;
        let response = response_prepared(&request, saved, &store).unwrap();
        let collapsed = response
            .frames
            .iter()
            .filter_map(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(document_frame_frame::Kind::LayoutNode(node)) => match node.node.as_ref().and_then(|node| node.kind.as_ref()) {
                    Some(document_layout_node_node::Kind::Section(section)) => Some(section.collapsed),
                    _ => None,
                },
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(collapsed.first(), Some(&true));
    }

    fn layout_nodes(response: &DocumentsGetResponse) -> Vec<(u64, Option<u64>, String, Vec<u32>)> {
        response
            .frames
            .iter()
            .filter_map(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(document_frame_frame::Kind::LayoutNode(node)) => {
                    let (name, widths) = match node.node.as_ref().and_then(|node| node.kind.as_ref()) {
                        Some(document_layout_node_node::Kind::Section(section)) => (section.node_id.clone(), Vec::new()),
                        Some(document_layout_node_node::Kind::Placement(placement)) => (placement.card_id.clone(), Vec::new()),
                        Some(document_layout_node_node::Kind::Grid(grid)) => (grid.node_id.clone(), grid.widths.clone()),
                        None => (String::new(), Vec::new()),
                    };
                    Some((node.ordinal, node.parent_ordinal, name, widths))
                }
                _ => None,
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn layouts_nest_their_cards_under_a_grid_node() {
        let (_root, store, mut saved, request) = fixture().await;
        let section = &mut saved.document.as_mut().unwrap().sections[0];
        let arranged = section.cards.split_off(1);
        section.cards.push(Card {
            body: Some(card::Body::Arrangement(Layout { widths: vec![2, 1], cards: arranged })),
            ..Default::default()
        });
        let full = response_prepared(&request, saved.clone(), &store).unwrap();
        assert_eq!(
            layout_nodes(&full),
            vec![
                (0, None, "results".into(), vec![]),
                (1, Some(0), "table".into(), vec![]),
                (2, Some(0), "layout-2".into(), vec![2, 1]),
                (3, Some(2), "summary".into(), vec![]),
                (4, Some(2), "plot".into(), vec![]),
            ]
        );
        assert!(results(&full, "summary").iter().any(|frame| matches!(
            frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()),
            Some(document_frame_frame::Kind::SummaryTile(_))
        )));
        let selected = response_prepared(
            &DocumentsGetRequest {
                card_ids: vec!["plot".into()],
                ..request.clone()
            },
            saved,
            &store,
        )
        .unwrap();
        assert_eq!(
            layout_nodes(&selected),
            vec![(0, None, "results".into(), vec![]), (1, Some(0), "layout-1".into(), vec![2, 1]), (2, Some(1), "plot".into(), vec![])]
        );
        assert_eq!(results(&selected, "plot"), results(&full, "plot"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn foreign_card_selectors() {
        let (_root, store, saved, mut request) = fixture().await;
        request.card_ids = vec!["missing".into()];
        assert!(matches!(response_prepared(&request, saved.clone(), &store), Err(Error::Invalid(_))));
        request.card_ids.clear();
        request.scope.as_mut().unwrap().cycle_id = "other".into();
        assert!(matches!(response_prepared(&request, saved, &store), Err(Error::Invalid(_))));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn saved_traces_replace_shown_traces() {
        let (_root, store, mut saved, request) = fixture().await;
        let mut trace = Trace {
            y: Some(DataExpression {
                label: "Again".into(),
                kind: Some(data_expression::Kind::Stream(FieldReference {
                    identifier: "readings".into(),
                    field: "ac_voltage_rms".into(),
                })),
            }),
            axis: TraceAxis::Right as i32,
            ..Default::default()
        };
        saved.preferences.get_mut("signal").unwrap().traces = vec![trace.clone(), trace.clone()];
        let response = response_prepared(&request, saved, &store).unwrap();
        let plot = response
            .frames
            .iter()
            .find_map(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(document_frame_frame::Kind::Binding(binding)) => match binding.result.as_ref().and_then(|result| result.kind.as_ref())
                {
                    Some(document_binding_result::Kind::Plot(plot)) => Some(plot.clone()),
                    _ => None,
                },
                _ => None,
            })
            .expect("plot binding");
        assert_eq!(plot.request.unwrap().y_expressions.len(), 2);
        assert_eq!(plot.traces, vec![trace.clone(), trace.clone()]);
        trace.axis = TraceAxis::Unspecified as i32;
        trace.y.as_mut().unwrap().label.clear();
        assert_eq!(plot.trace_choices, vec![trace.y.clone().unwrap().label("AC Voltage RMS")]);
        assert_eq!(plot.document_traces, vec![trace]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn transformed_traces_offer_their_source_fields() {
        let (_root, store, mut saved, request) = fixture().await;
        let column = DataExpression {
            label: String::new(),
            kind: Some(data_expression::Kind::Stream(FieldReference {
                identifier: "readings".into(),
                field: "ac_voltage_rms".into(),
            })),
        };
        let scaled = Trace {
            y: Some(DataExpression {
                label: String::new(),
                kind: Some(data_expression::Kind::Arithmetic(Box::new(ArithmeticExpression {
                    left: Some(Box::new(column.clone())),
                    operator: ArithmeticOperator::Multiply as i32,
                    right: Some(Box::new(DataExpression::from(1000.0))),
                }))),
            }),
            ..Default::default()
        };
        saved.preferences.get_mut("signal").unwrap().traces = vec![scaled];
        let response = response_prepared(&request, saved, &store).unwrap();
        let plot = response
            .frames
            .iter()
            .find_map(|frame| match frame.frame.as_ref().and_then(|frame| frame.kind.as_ref()) {
                Some(document_frame_frame::Kind::Binding(binding)) => match binding.result.as_ref().and_then(|result| result.kind.as_ref())
                {
                    Some(document_binding_result::Kind::Plot(plot)) => Some(plot.clone()),
                    _ => None,
                },
                _ => None,
            })
            .expect("plot binding");
        // A Scaled Trace Still Lets the Viewer Add the Other Columns of Its Stream.
        assert_eq!(plot.trace_choices, vec![column.label("AC Voltage RMS")]);
    }
}
