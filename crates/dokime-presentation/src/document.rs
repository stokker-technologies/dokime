// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Assemble paged captures in declaration order, expanding each repeat in its own scope.

use crate::{format, quantity::Quantity};
use dokime_protocol::{
    host::{
        document_binding_result::Kind as Binding, document_card_body::Kind as Body, document_frame_frame::Kind as Frame,
        document_layout_node_node::Kind as Layout, *,
    },
    model::{Metadata, Value, value::Kind},
};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Document<'a> {
    pub header: &'a DocumentHeader,
    pub nodes: Vec<Node<'a>>,
    pub warnings: Vec<&'a DocumentWarning>,
}
pub enum Node<'a> {
    Section {
        metadata: &'a Metadata,
        collapsed: bool,
        loading: bool,
        unavailable: Option<&'a str>,
        children: Vec<Self>,
    },
    Grid {
        layout: &'a DocumentGrid,
        children: Vec<Self>,
    },
    Card {
        placement: &'a DocumentPlacement,
        source: &'a DocumentCard,
        binding: &'a DocumentBinding,
        rows: Vec<BTreeMap<&'a str, String>>,
        groups: Vec<Group<'a>>,
    },
}
pub struct Group<'a> {
    pub group: &'a DocumentSummaryGroup,
    pub tiles: Vec<Tile<'a>>,
}
pub struct Tile<'a> {
    pub source: &'a DocumentSummaryTile,
    pub label: String,
    pub text: Quantity,
    pub exact: String,
    pub detail: &'a str,
    pub state: DocumentSummaryState,
}

impl Node<'_> {
    pub fn span(&self, tracks: u32) -> ([u32; 5], u32) {
        // A plot with traces carries its legend table under the chart, too wide to share a row.
        if let Self::Card { placement, binding, .. } = self
            && matches!(binding.result.as_ref().and_then(|r| r.kind.as_ref()), Some(Binding::Plot(def)) if !def.traces.is_empty())
        {
            return ([tracks.clamp(1, 12); 5], placement.row_span.max(1));
        }
        let (columns, rows) = match self {
            Self::Card { placement: p, .. } => (p.column_span.as_ref(), p.row_span),
            Self::Grid { layout: g, .. } => (g.column_span.as_ref(), g.row_span),
            Self::Section { .. } => (None, 1),
        };
        (spans(columns, tracks), rows.max(1))
    }
}
fn spans(span: Option<&DocumentSpan>, tracks: u32) -> [u32; 5] {
    let mut width = 12;
    span.map_or([tracks.clamp(1, 12); 5], |s| {
        [Some(s.base), s.sm, s.md, s.lg, s.xl].map(|v| {
            width = v.unwrap_or(width).clamp(1, tracks.clamp(1, 12));
            width
        })
    })
}
fn cell(v: &Value) -> String {
    match v.kind {
        Some(Kind::Number(x)) if x.is_finite() => format::decimal(x, 3),
        Some(Kind::Number(_)) => "-".into(),
        _ => format::value(v, None),
    }
}
fn reason(s: Option<&str>) -> Result<Option<&str>, &'static str> {
    if s.is_some_and(|s| s.trim().is_empty() || s.len() > 512) { Err("Invalid unavailable reason") } else { Ok(s) }
}
pub fn tile(t: &DocumentSummaryTile) -> Result<Tile<'_>, &'static str> {
    let m = t.metadata.as_ref().ok_or("Missing tile metadata")?;
    let label = m.label.clone();
    if let Some(detail) = reason(t.unavailable.as_deref())? {
        if t.value.is_some() || t.state.is_some() {
            return Err("Unavailable tile has a result");
        }
        return Ok(Tile {
            source: t,
            label,
            text: "Unavailable".into(),
            exact: String::new(),
            detail,
            state: DocumentSummaryState::Muted,
        });
    }
    let mut exact = t.value.as_ref().map_or_else(|| "-".into(), cell);
    let mut text = exact.clone();
    let shown;
    if let Some(v) = &t.value
        && let Some(n) = format::numeric(v)
    {
        let float = matches!(v.kind, Some(Kind::Number(_)));
        if float && t.format() == DocumentSummaryFormat::Percent {
            exact = format!("{n:.d$}", d = usize::from(n.abs() < 10.));
            text = exact.clone();
        } else if float && text.len() > 12 {
            text = format::compact_decimal(&n.to_string())
        }
        let duration = t.format() == DocumentSummaryFormat::Duration;
        let unit = match t.unit.as_deref().unwrap_or_default() {
            _ if t.format() == DocumentSummaryFormat::Percent => "%",
            "" if duration => "s",
            unit => unit,
        };
        exact = Quantity::new(exact, unit).to_string();
        shown = duration.then(|| Quantity::time(n, unit)).flatten().unwrap_or_else(|| Quantity::new(text, unit));
    } else {
        shown = text.into();
    }
    Ok(Tile {
        source: t,
        label,
        text: shown,
        exact,
        detail: &m.description,
        state: t.state(),
    })
}

#[derive(Default)]
struct Capture<'a> {
    nodes: Vec<&'a Layout>,
    children: HashMap<Option<usize>, Vec<usize>>,
    cards: HashMap<&'a str, &'a DocumentCard>,
    bindings: HashMap<&'a str, &'a DocumentBinding>,
    rows: HashMap<&'a str, Vec<&'a DocumentTableRow>>,
    groups: HashMap<&'a str, Vec<Group<'a>>>,
    sections: HashMap<&'a str, &'a DocumentSectionIdentity>,
    repeats: HashMap<&'a str, (&'a DocumentRepeatSelection, Vec<&'a DocumentRepeatInstance>)>,
    budget: usize,
}
fn id(m: &Option<Metadata>) -> Result<&str, &'static str> {
    m.as_ref().map(|m| m.identifier.as_str()).filter(|s| !s.is_empty()).ok_or("Missing identity")
}
fn result(b: &DocumentBinding) -> Option<&Binding> {
    b.result.as_ref()?.kind.as_ref()
}

pub fn assemble(pages: &[DocumentsGetResponse]) -> Result<Document<'_>, &'static str> {
    let mut c = Capture { budget: 4096, ..Default::default() };
    let mut header = None;
    let mut warnings = vec![];
    let mut path = vec![];
    let mut complete = None;
    let mut structured = false;
    let mut evidence = false;
    let mut completed = HashSet::new();
    let mut definitions = HashMap::<&str, Vec<(u64, u64)>>::new();
    for (index, frame) in pages.iter().flat_map(|p| &p.frames).enumerate() {
        let f = frame.frame.as_ref().and_then(|f| f.kind.as_ref()).ok_or("Missing frame")?;
        if complete.is_some() || (index == 0) != matches!(f, Frame::Header(_)) {
            return Err("Misplaced frame");
        }
        match f {
            Frame::Header(h) => {
                if h.document_id.is_empty() || h.metadata.is_none() {
                    return Err("Missing document identity");
                }
                header = Some(h)
            }
            Frame::LayoutNode(n) => {
                if n.ordinal != c.nodes.len() as u64 || n.ordinal >= 4096 {
                    return Err("Invalid layout ordinal");
                }
                let parent = if let Some(p) = n.parent_ordinal {
                    let pos = path.iter().position(|&i| i == p).ok_or("Invalid layout parent")?;
                    path.truncate(pos + 1);
                    if matches!(c.nodes[p as usize], Layout::Placement(_)) {
                        return Err("Card cannot contain children");
                    }
                    Some(p as usize)
                } else {
                    path.clear();
                    None
                };
                if path.len() >= 32 {
                    return Err("Layout too deep");
                }
                path.push(n.ordinal);
                c.children.entry(parent).or_default().push(c.nodes.len());
                c.nodes.push(n.node.as_ref().and_then(|n| n.kind.as_ref()).ok_or("Missing layout")?)
            }
            Frame::Card(card) => {
                let key = id(&card.metadata)?;
                if c.cards.insert(key, card).is_some() || c.cards.len() > 4096 {
                    return Err("Duplicate or excessive cards");
                }
                match card.body.as_ref().and_then(|b| b.kind.as_ref()).ok_or("Missing card body")? {
                    Body::Table(_) => {
                        c.rows.insert(key, vec![]);
                    }
                    Body::Summary(_) => {
                        definitions.insert(key, vec![]);
                    }
                    _ => (),
                }
            }
            Frame::TableRow(r) => {
                let source = c.bindings.get(r.card_id.as_str()).map_or(r.card_id.as_str(), |b| b.source_id.as_str());
                if !c.rows.contains_key(source) {
                    return Err("Unknown table");
                }
                let rows = c.rows.entry(&r.card_id).or_default();
                if r.ordinal != rows.len() as u64 || r.values.is_none() {
                    return Err("Invalid table row");
                }
                rows.push(r)
            }
            Frame::GroupDefinition(g) => {
                let groups = definitions.get_mut(g.card_id.as_str()).ok_or("Unknown summary")?;
                if g.ordinal != groups.len() as u64 || g.metadata.is_none() {
                    return Err("Invalid group definition");
                }
                groups.push((g.tile_count, 0))
            }
            Frame::TileDefinition(t) => {
                let (_, count) = definitions
                    .get_mut(t.card_id.as_str())
                    .and_then(|g| g.get_mut(usize::try_from(t.group_ordinal).ok()?))
                    .ok_or("Unknown group")?;
                if t.ordinal != *count || t.metadata.is_none() || t.value.is_none() {
                    return Err("Invalid tile definition");
                }
                *count += 1
            }
            Frame::Binding(b) => {
                let key = id(&b.metadata)?;
                let body = c.cards.get(b.source_id.as_str()).and_then(|s| s.body.as_ref()?.kind.as_ref()).ok_or("Unknown source")?;
                if let Some(old) = c.bindings.insert(key, b)
                    && (!structured || !matches!(result(old), Some(Binding::Pending(_))))
                {
                    return Err("Duplicate binding");
                }
                match result(b) {
                    Some(Binding::Summary(_)) if matches!(body, Body::Summary(_)) => {
                        c.groups.insert(key, vec![]);
                    }
                    Some(Binding::Pending(_) | Binding::Failure(_)) => (),
                    Some(Binding::Plot(_)) if matches!(body,Body::Owner(o) if o.kind()==DocumentCardKind::Plot) => (),
                    Some(Binding::Literal(true))
                        if !matches!(body, Body::Summary(_)) && !matches!(body,Body::Owner(o) if o.kind()==DocumentCardKind::Plot) => {}
                    _ => return Err("Binding does not match source"),
                }
            }
            Frame::SummaryGroup(g) => {
                let groups = c.groups.get_mut(g.card_id.as_str()).ok_or("Unknown binding")?;
                if g.ordinal != groups.len() as u64 || g.metadata.is_none() {
                    return Err("Invalid group");
                }
                groups.push(Group { group: g, tiles: vec![] })
            }
            Frame::SummaryTile(t) => {
                let g = c
                    .groups
                    .get_mut(t.card_id.as_str())
                    .and_then(|g| g.get_mut(usize::try_from(t.group_ordinal).ok()?))
                    .ok_or("Unknown group")?;
                if t.ordinal != g.tiles.len() as u64 {
                    return Err("Invalid tile order");
                }
                g.tiles.push(tile(t)?)
            }
            Frame::RepeatSelection(r) => {
                if r.node_id.is_empty() || c.repeats.insert(&r.node_id, (r, vec![])).is_some_and(|(old, _)| !old.pending) {
                    return Err("Invalid repeat");
                }
            }
            Frame::RepeatInstance(i) => {
                let (_, items) = c.repeats.get_mut(i.selection_id.as_str()).ok_or("Unknown repeat")?;
                if i.ordinal != items.len() as u64
                    || i.suffix.is_empty()
                    || i.node_id.is_empty()
                    || !i.filter.as_ref().is_some_and(|f| f.expression.is_some() && f.value.is_some())
                {
                    return Err("Invalid repeat instance");
                }
                items.push(i)
            }
            Frame::SectionIdentity(s) => {
                if s.metadata.is_none() || s.node_id.is_empty() || c.sections.insert(&s.node_id, s).is_some() {
                    return Err("Invalid section");
                }
            }
            Frame::SectionRemoval(s) => {
                if !structured || c.sections.remove(s.as_str()).is_none() {
                    return Err("Unknown section");
                }
            }
            Frame::Warning(w) => warnings.push(w),
            Frame::StructureComplete(v) | Frame::Completion(v) => {
                if v.frame_count != index as u64 + 1
                    || v.card_count != c.cards.len() as u64
                    || v.binding_count != c.bindings.len() as u64
                    || v.section_count != c.sections.len() as u64
                    || v.repeat_count != c.repeats.len() as u64
                    || v.layout_node_count != c.nodes.len() as u64
                {
                    return Err("Frame counts differ");
                }
                if matches!(f, Frame::Completion(_)) {
                    if !evidence {
                        return Err("Missing evidence");
                    }
                    complete = Some(v)
                } else if structured {
                    return Err("Duplicate structure");
                } else {
                    structured = true
                }
            }
            Frame::EvidenceCut(_) if structured && !evidence => evidence = true,
            Frame::ExpansionComplete(_) if structured => (),
            Frame::CardComplete(k)
                if evidence
                    && completed.insert(k)
                    && c.bindings.get(k.as_str()).is_some_and(|b| !matches!(result(b), Some(Binding::Pending(_)))) => {}
            Frame::ArtifactCut(_) | Frame::Page(_) if evidence => (),
            _ => return Err("Misplaced frame"),
        }
    }
    let end = complete.ok_or("Incomplete document")?;
    for (k, card) in &c.cards {
        match card.body.as_ref().and_then(|b| b.kind.as_ref()) {
            Some(Body::Summary(s)) if s.group_count != definitions[k].len() as u64 || definitions[k].iter().any(|(a, b)| a != b) => {
                return Err("Incomplete definitions");
            }
            _ => (),
        }
    }
    if !end.partial && c.bindings.values().any(|b| matches!(result(b), Some(Binding::Pending(_)))) {
        return Err("Incomplete binding");
    }
    if c.bindings.len() > 4096 || (!end.partial && c.repeats.values().any(|(r, _)| r.pending)) {
        return Err("Invalid expansion");
    }
    let nodes = c.expand(None, "")?;
    if !(c.bindings.is_empty() && c.sections.is_empty() && c.repeats.is_empty()) {
        return Err("Unused document identities");
    }
    Ok(Document {
        header: header.ok_or("Missing header")?,
        nodes,
        warnings,
    })
}
impl<'a> Capture<'a> {
    fn expand(&mut self, parent: Option<usize>, suffix: &str) -> Result<Vec<Node<'a>>, &'static str> {
        let mut out = vec![];
        for i in self.children.get(&parent).cloned().unwrap_or_default() {
            match self.nodes[i] {
                Layout::Placement(p) => {
                    let binding = self.bindings.remove(format!("{}{suffix}", p.card_id).as_str()).ok_or("Missing binding")?;
                    if binding.source_id != p.card_id {
                        return Err("Mismatched binding");
                    }
                    let source = self.cards[p.card_id.as_str()];
                    let key = id(&binding.metadata)?;
                    let table = self.rows.get(key);
                    if let Some(Body::Table(t)) = source.body.as_ref().and_then(|b| b.kind.as_ref())
                        && matches!(result(binding), Some(Binding::Literal(_)))
                        && t.row_count != table.map_or(0, Vec::len) as u64
                    {
                        return Err("Incomplete table");
                    }
                    let rows = table
                        .into_iter()
                        .flatten()
                        .map(|r| r.values.as_ref().unwrap().cells.iter().map(|(k, v)| (k.as_str(), cell(v))).collect())
                        .collect();
                    let groups = self.groups.remove(key).unwrap_or_default();
                    if let Some(Binding::Summary(s)) = result(binding)
                        && (s.group_count != groups.len() as u64 || groups.iter().any(|g| g.group.tile_count != g.tiles.len() as u64))
                    {
                        return Err("Incomplete summary");
                    }
                    out.push(Node::Card {
                        placement: p,
                        source,
                        binding,
                        rows,
                        groups,
                    })
                }
                Layout::Grid(layout) => {
                    let children = self.expand(Some(i), suffix)?;
                    if !children.is_empty() {
                        out.push(Node::Grid { layout, children })
                    }
                }
                Layout::Section(s) => {
                    let key = format!("{}{suffix}", s.node_id);
                    let mut instances = vec![(key.as_str(), suffix.to_owned())];
                    if s.repeat.is_some() {
                        let (r, items) = self.repeats.remove(key.as_str()).ok_or("Missing repeat")?;
                        if r.pending {
                            out.push(Node::Section {
                                metadata: s.metadata.as_ref().ok_or("Missing metadata")?,
                                loading: true,
                                unavailable: None,
                                children: vec![],
                                collapsed: s.collapsed,
                            });
                            continue;
                        }
                        if r.instance_count != items.len() as u64 || items.len() > 4096 {
                            return Err("Invalid repeat count");
                        }
                        if items.is_empty()
                            && let Some(failed) = self.sections.remove(key.as_str())
                        {
                            let unavailable = reason(failed.unavailable.as_deref())?.ok_or("Missing reason")?;
                            out.push(Node::Section {
                                metadata: failed.metadata.as_ref().unwrap(),
                                loading: false,
                                unavailable: Some(unavailable),
                                children: vec![],
                                collapsed: s.collapsed,
                            });
                            continue;
                        }
                        instances.clear();
                        let mut seen = HashSet::new();
                        for item in items {
                            if !seen.insert(&item.suffix) {
                                return Err("Duplicate suffix");
                            }
                            instances.push((&item.node_id, format!("{suffix}.{}", item.suffix)))
                        }
                    }
                    for (key, path) in instances {
                        let children = self.expand(Some(i), &path)?;
                        if children.is_empty() {
                            continue;
                        }
                        let section = self.sections.remove(key).ok_or("Missing section")?;
                        if section.unavailable.is_some() {
                            return Err("Unavailable section has children");
                        }
                        out.push(Node::Section {
                            metadata: section.metadata.as_ref().unwrap(),
                            collapsed: s.collapsed,
                            loading: false,
                            unavailable: None,
                            children,
                        })
                    }
                }
            }
        }
        self.budget = self.budget.checked_sub(out.len()).ok_or("Document too large")?;
        out.sort_by_key(|n| match n {
            Node::Card { placement, .. } => placement.order,
            Node::Grid { layout, .. } => layout.order,
            _ => 0,
        });
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(kind: Frame) -> DocumentFrame {
        DocumentFrame {
            frame: Some(DocumentFrameFrame { kind: Some(kind) }),
        }
    }
    #[test]
    fn partial_table_then_completed_page() {
        let metadata = Some(Metadata {
            identifier: "a".into(),
            ..Default::default()
        });
        let binding = |kind| {
            frame(Frame::Binding(DocumentBinding {
                metadata: metadata.clone(),
                source_id: "a".into(),
                result: Some(DocumentBindingResult { kind: Some(kind) }),
            }))
        };
        let counts = DocumentCompletion {
            frame_count: 5,
            card_count: 1,
            binding_count: 1,
            layout_node_count: 1,
            ..Default::default()
        };
        let placement = DocumentPlacement {
            card_id: "a".into(),
            column_span: Some(DocumentSpan {
                base: 16,
                md: Some(4),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut pages = [
            DocumentsGetResponse {
                frames: vec![
                    frame(Frame::Header(DocumentHeader {
                        metadata: metadata.clone(),
                        document_id: "d".into(),
                        ..Default::default()
                    })),
                    frame(Frame::Card(DocumentCard {
                        metadata: metadata.clone(),
                        body: Some(DocumentCardBody {
                            kind: Some(Body::Table(DocumentTable { row_count: 1 })),
                        }),
                        ..Default::default()
                    })),
                    binding(Binding::Pending(true)),
                    frame(Frame::LayoutNode(DocumentLayoutNode {
                        ordinal: 0,
                        parent_ordinal: None,
                        node: Some(DocumentLayoutNodeNode { kind: Some(Layout::Placement(placement)) }),
                    })),
                    frame(Frame::StructureComplete(counts)),
                    frame(Frame::EvidenceCut(DocumentEvidenceCut::default())),
                ],
                ..Default::default()
            },
            DocumentsGetResponse {
                frames: vec![frame(Frame::Completion(DocumentCompletion { partial: true, frame_count: 7, ..counts }))],
                ..Default::default()
            },
        ];
        assert_eq!(assemble(&pages).unwrap().nodes[0].span(12), ([12, 12, 4, 4, 4], 1));
        pages[1].frames = vec![
            frame(Frame::TableRow(DocumentTableRow {
                card_id: "a".into(),
                values: Some(Default::default()),
                ordinal: 0,
            })),
            binding(Binding::Literal(true)),
            frame(Frame::CardComplete("a".into())),
            frame(Frame::Completion(DocumentCompletion { frame_count: 10, ..counts })),
        ];
        assert!(matches!(&assemble(&pages).unwrap().nodes[0],Node::Card{rows,..} if rows.len()==1));
        pages[1].frames.pop();
        assert!(assemble(&pages).is_err());
    }
    #[test]
    fn summary_keeps_authored_order_exact_digits_and_default_width() {
        let meta = |name: &str| {
            Some(Metadata {
                identifier: name.into(),
                label: name.into(),
                ..Default::default()
            })
        };
        let summary = DocumentSummary { group_count: 1 };
        let counts = DocumentCompletion {
            frame_count: 8,
            card_count: 1,
            binding_count: 1,
            layout_node_count: 1,
            ..Default::default()
        };
        let names = ["Voltage", "Attempts"];
        let mut frames = vec![
            frame(Frame::Header(DocumentHeader {
                metadata: meta("Run"),
                document_id: "report".into(),
                ..Default::default()
            })),
            frame(Frame::Card(DocumentCard {
                metadata: meta("Results"),
                body: Some(DocumentCardBody { kind: Some(Body::Summary(summary)) }),
                ..Default::default()
            })),
            frame(Frame::GroupDefinition(DocumentSummaryGroupDefinition {
                card_id: "Results".into(),
                tile_count: 2,
                metadata: meta("Readings"),
                ..Default::default()
            })),
        ];
        for (i, name) in names.iter().enumerate() {
            frames.push(frame(Frame::TileDefinition(DocumentSummaryTileDefinition {
                card_id: "Results".into(),
                ordinal: i as u64,
                metadata: meta(name),
                value: Some(Default::default()),
                ..Default::default()
            })));
        }
        frames.extend([
            frame(Frame::Binding(DocumentBinding {
                metadata: meta("Results"),
                source_id: "Results".into(),
                result: Some(DocumentBindingResult { kind: Some(Binding::Summary(summary)) }),
            })),
            frame(Frame::LayoutNode(DocumentLayoutNode {
                node: Some(DocumentLayoutNodeNode {
                    kind: Some(Layout::Placement(DocumentPlacement {
                        card_id: "Results".into(),
                        ..Default::default()
                    })),
                }),
                ..Default::default()
            })),
            frame(Frame::StructureComplete(counts)),
            frame(Frame::EvidenceCut(Default::default())),
            frame(Frame::SummaryGroup(DocumentSummaryGroup {
                card_id: "Results".into(),
                tile_count: 2,
                metadata: meta("Readings"),
                ..Default::default()
            })),
        ]);
        for (i, name) in names.iter().enumerate() {
            let kind = if i == 0 { Kind::Number(12345.625) } else { Kind::UnsignedInteger(9007199254740993) };
            frames.push(frame(Frame::SummaryTile(DocumentSummaryTile {
                card_id: "Results".into(),
                ordinal: i as u64,
                metadata: meta(name),
                value: Some(Value { kind: Some(kind) }),
                ..Default::default()
            })));
        }
        frames.push(frame(Frame::CardComplete("Results".into())));
        frames.push(frame(Frame::Completion(DocumentCompletion { frame_count: 14, ..counts })));
        let pages = [DocumentsGetResponse { frames, ..Default::default() }];
        let doc = assemble(&pages).unwrap();
        assert_eq!(doc.nodes[0].span(12), ([12; 5], 1));
        let Node::Card { groups, .. } = &doc.nodes[0] else { panic!() };
        let values = groups[0].tiles.iter().map(|t| (t.label.as_str(), t.text.to_string())).collect::<Vec<_>>();
        assert_eq!(values, [("Voltage", "12345.625".to_owned()), ("Attempts", "9007199254740993".to_owned())]);
    }

    #[test]
    fn unavailable_is_exclusive() {
        let mut t = DocumentSummaryTile {
            metadata: Some(Metadata {
                label: "Current".into(),
                ..Default::default()
            }),
            unit: Some("A".into()),
            unavailable: Some("Missing sample".into()),
            ..Default::default()
        };
        let v = tile(&t).unwrap();
        assert_eq!(v.label, "Current");
        assert_eq!(v.text.to_string(), "Unavailable");
        t.value = Some(Value {
            kind: Some(Kind::UnsignedInteger(u64::MAX)),
        });
        assert!(tile(&t).is_err());
        t.unavailable = None;
        assert_eq!(tile(&t).unwrap().text.to_string(), format!("{} A", u64::MAX))
    }
}
