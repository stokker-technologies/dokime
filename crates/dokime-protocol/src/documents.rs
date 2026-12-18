/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Document, Section, Card, Plot and Trace Values
//
// Each value is a plain struct with named fields. Compose standalone values with struct literals and
// `..Default::default()` (or `..Trace::from(y)` / `..Section::new(label)`), then pass them into the
// value that holds them; every value converts into its canonical message with `From`.

/* === Modules === */

/* === Re-Exports === */

/// A grid chart's row, column and frame bindings with their entries and highlights.
pub use crate::model::GridChart as Grid;
pub use crate::model::{
    AxisScale, BarArrangement, ColorScale, ContourRender, DocumentFilter, GridAxisEntry, GridHighlight, PlotStyle, Reduction,
    ReferenceBand, ReferenceLine, TraceAxis, XyInterval,
};

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::model::{self, CardLayout, DataExpression, EvidenceCard, Metadata, PlotKind, SectionRepeat, SummaryTile, card, metadata};

/* === Constants === */

/* === Macros === */

/// One struct per plot kind; each carries every plot option and converts into a canonical plot and card.
macro_rules! plot_kinds {
    ($($(#[$meta:meta])* $name:ident => $kind:ident $(, reduction = $reduction:ident)?;)+) => {$(
        $(#[$meta])*
        #[derive(Clone, Debug, PartialEq)]
        pub struct $name {
            /// The plot's title; left empty, the first trace names it.
            pub label: String,
            /// A stable identifier; left empty, it derives from the label.
            pub id: String,
            pub x: Option<DataExpression>,
            /// The plotted values, one trace each; an expression converts into a left-axis trace.
            pub y: Vec<Trace>,
            pub unit: String,
            /// The columns the card spans: of twelve in a section, or of its layout's widths.
            pub columns: Option<u32>,
            /// The rows the card spans in its section or layout.
            pub rows: Option<u32>,
            pub series_by: Option<DataExpression>,
            pub cells: Option<DataExpression>,
            pub facet: Option<DataExpression>,
            pub filters: Vec<DocumentFilter>,
            pub style: PlotStyle,
            pub x_scale: AxisScale,
            pub y_scale: AxisScale,
            pub reduction: Option<Reduction>,
            pub render: ContourRender,
            pub arrangement: Option<BarArrangement>,
            pub interval: Option<XyInterval>,
            pub pareto: bool,
            pub hole: Option<f64>,
            pub sample_rate_hz: Option<f64>,
            pub input_samples: Option<u32>,
            pub bins: Option<u32>,
            pub display_points: Option<u32>,
            pub grid: Option<Grid>,
            pub reference_lines: Vec<ReferenceLine>,
            pub reference_bands: Vec<ReferenceBand>,
            pub markers: Vec<String>,
        }

        impl Default for $name {
            fn default() -> Self {
                Self {
                    label: String::new(),
                    id: String::new(),
                    x: None,
                    y: Vec::new(),
                    unit: String::new(),
                    columns: None,
                    rows: None,
                    series_by: None,
                    cells: None,
                    facet: None,
                    filters: Vec::new(),
                    style: PlotStyle::default(),
                    x_scale: AxisScale::default(),
                    y_scale: AxisScale::default(),
                    reduction: None $(.or(Some(Reduction::$reduction)))?,
                    render: ContourRender::default(),
                    arrangement: None,
                    interval: None,
                    pareto: false,
                    hole: None,
                    sample_rate_hz: None,
                    input_samples: None,
                    bins: None,
                    display_points: None,
                    grid: None,
                    reference_lines: Vec::new(),
                    reference_bands: Vec::new(),
                    markers: Vec::new(),
                }
            }
        }

        impl From<$name> for model::Plot {
            fn from(plot: $name) -> Self {
                let traces: Vec<model::Trace> = plot.y.into_iter().map(Into::into).collect();
                let label = if plot.label.is_empty() {
                    traces
                        .first()
                        .and_then(|trace| trace.z.as_ref().or(trace.y.as_ref()))
                        .or(plot.x.as_ref())
                        .map_or_else(|| "Plot".into(), expression_label)
                } else {
                    plot.label
                };
                model::Plot {
                    metadata: Some(identified(label, plot.id)),
                    kind: PlotKind::$kind as i32,
                    x: plot.x,
                    series_by: plot.series_by,
                    filters: plot.filters,
                    unit: plot.unit,
                    marker_records: plot.markers,
                    histogram_bins: plot.bins,
                    sample_rate_hz: plot.sample_rate_hz,
                    display_points: plot.display_points,
                    reference_lines: plot.reference_lines,
                    reference_bands: plot.reference_bands,
                    arrangement: plot.arrangement.map(|value| value as i32),
                    pareto: plot.pareto,
                    hole: plot.hole,
                    interval: plot.interval.map(|value| value as i32),
                    reduction: plot.reduction.map(|value| value as i32),
                    render: plot.render as i32,
                    grid: plot.grid,
                    style: plot.style as i32,
                    x_scale: plot.x_scale as i32,
                    y_scale: plot.y_scale as i32,
                    input_samples: plot.input_samples,
                    cell: plot.cells,
                    facet: plot.facet,
                    traces,
                }
            }
        }

        impl From<$name> for model::Card {
            fn from(plot: $name) -> Self {
                let layout = placement(plot.columns, plot.rows);
                let plot = model::Plot::from(plot);
                model::Card {
                    metadata: plot.metadata.clone(),
                    body: Some(card::Body::Plot(plot)),
                    layout,
                    ..Default::default()
                }
            }
        }
    )+};
}

/* === Type Aliases === */

/* === Structs === */

/// One plotted value: its own y, optional z and colour, drawn against the plot's axes.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub y: Option<DataExpression>,
    pub z: Option<DataExpression>,
    pub color: Option<DataExpression>,
    pub color_scale: ColorScale,
    pub axis: TraceAxis,
}

plot_kinds! {
    TimeSeries => TimeSeries;
    FrequencySeries => FrequencySeries;
    Xy => Xy;
    Trajectory => Trajectory;
    /// A contour reads each trace's z over the plot's x and the trace's y.
    Contour => Contour;
    /// A heat strip shows each cell's last value unless another reduction is chosen.
    HeatStrip => HeatStrip, reduction = Last;
    GridChart => GridChart;
    Bar => Bar;
    Pie => Pie;
    /// A histogram bins the plot's x.
    Histogram => Histogram;
    BoxPlot => BoxPlot;
}

/// A titled group of cards and nested sections, optionally repeated once per distinct value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub label: String,
    pub id: String,
    pub cards: Vec<model::Card>,
    pub sections: Vec<Section>,
    pub repeat: Option<Repeat>,
    /// Starts the section closed; readers can still open and close every section.
    pub collapsed: bool,
}

/// Repeats a section once per distinct value, labelled from the template.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Repeat {
    pub value: Option<DataExpression>,
    pub label_template: String,
    pub order_by: Option<DataExpression>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Document {
    pub label: String,
    pub id: String,
    pub sections: Vec<Section>,
}

/// A card of headline values.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub label: String,
    pub tiles: Vec<Tile>,
    /// The columns the card spans: of twelve in a section, or of its layout's widths.
    pub columns: Option<u32>,
    pub rows: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tile {
    pub label: String,
    pub value: Option<DataExpression>,
    pub unit: String,
}

/// A Markdown card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Text {
    pub label: String,
    pub markdown: String,
    pub columns: Option<u32>,
    pub rows: Option<u32>,
}

/// The execution's records.
#[derive(Clone, Debug, PartialEq)]
pub struct Records {
    pub label: String,
    pub id: String,
    pub columns: Option<u32>,
    pub rows: Option<u32>,
}

/// The execution's traceability evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Traceability {
    pub label: String,
    pub columns: Option<u32>,
    pub rows: Option<u32>,
}

/// A borderless grid: its cards fill columns of relative `widths` left to right, then wrap onto the next row.
/// No widths stacks the cards in one column; `widths: vec![1, 1]` sets two cards side by side.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Relative column widths; `vec![2, 1]` gives the first column two thirds of the width.
    pub widths: Vec<u32>,
    pub cards: Vec<model::Card>,
    /// The columns the layout spans: of twelve in a section, or of its parent layout's widths.
    pub columns: Option<u32>,
    pub rows: Option<u32>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/// A left-axis trace of `y`; set any other field with struct update syntax.
impl From<DataExpression> for Trace {
    fn from(y: DataExpression) -> Self {
        Self { y: Some(y), ..Self::default() }
    }
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            y: None,
            z: None,
            color: None,
            color_scale: ColorScale::Thermal,
            axis: TraceAxis::Left,
        }
    }
}

impl From<Trace> for model::Trace {
    fn from(trace: Trace) -> Self {
        let colored = trace.color.is_some();
        model::Trace {
            y: trace.y,
            z: trace.z,
            color: trace.color,
            color_scale: if colored { trace.color_scale as i32 } else { ColorScale::Unspecified as i32 },
            axis: trace.axis as i32,
        }
    }
}

impl Section {
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), ..Self::default() }
    }
}

impl From<Section> for model::Section {
    fn from(section: Section) -> Self {
        model::Section {
            metadata: Some(identified(section.label, section.id)),
            cards: section.cards,
            sections: section.sections.into_iter().map(Into::into).collect(),
            repeat: section.repeat.map(|repeat| SectionRepeat {
                value: repeat.value,
                label_template: repeat.label_template,
                order_by: repeat.order_by,
            }),
            collapsed: section.collapsed,
        }
    }
}

impl Document {
    pub fn new(label: impl Into<String>) -> Self {
        Self { label: label.into(), ..Self::default() }
    }
}

impl From<Document> for model::Document {
    fn from(document: Document) -> Self {
        model::Document {
            metadata: Some(identified(document.label, document.id)),
            sections: document.sections.into_iter().map(Into::into).collect(),
        }
    }
}

impl Default for Summary {
    fn default() -> Self {
        Self {
            label: "Summary".into(),
            tiles: Vec::new(),
            columns: None,
            rows: None,
        }
    }
}

impl From<Summary> for model::Card {
    fn from(summary: Summary) -> Self {
        let tiles = summary
            .tiles
            .into_iter()
            .map(|tile| SummaryTile {
                metadata: Some(metadata::from_label(tile.label)),
                value: tile.value,
                unit: tile.unit,
            })
            .collect();
        model::Card {
            metadata: Some(metadata::from_label(summary.label)),
            body: Some(card::Body::Summary(model::Summary { tiles })),
            layout: placement(summary.columns, summary.rows),
            ..Default::default()
        }
    }
}

impl From<Text> for model::Card {
    fn from(text: Text) -> Self {
        model::Card {
            metadata: Some(metadata::from_label(text.label)),
            body: Some(card::Body::Markdown(text.markdown)),
            layout: placement(text.columns, text.rows),
            ..Default::default()
        }
    }
}

impl Default for Records {
    fn default() -> Self {
        Self {
            label: "Records".into(),
            id: String::new(),
            columns: None,
            rows: None,
        }
    }
}

impl From<Records> for model::Card {
    fn from(records: Records) -> Self {
        model::Card {
            metadata: Some(identified(records.label, records.id)),
            body: Some(card::Body::Evidence(EvidenceCard::Records as i32)),
            layout: placement(records.columns, records.rows),
            ..Default::default()
        }
    }
}

impl Default for Traceability {
    fn default() -> Self {
        Self {
            label: "Traceability".into(),
            columns: None,
            rows: None,
        }
    }
}

impl From<Traceability> for model::Card {
    fn from(traceability: Traceability) -> Self {
        model::Card {
            metadata: Some(metadata::from_label(traceability.label)),
            body: Some(card::Body::Evidence(EvidenceCard::Traceability as i32)),
            layout: placement(traceability.columns, traceability.rows),
            ..Default::default()
        }
    }
}

impl From<Layout> for model::Card {
    fn from(layout: Layout) -> Self {
        model::Card {
            body: Some(card::Body::Arrangement(model::Layout {
                widths: layout.widths,
                cards: layout.cards,
            })),
            layout: placement(layout.columns, layout.rows),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// A card's spans, absent when it declares neither so the card fills its row.
fn placement(columns: Option<u32>, rows: Option<u32>) -> Option<CardLayout> {
    (columns.is_some() || rows.is_some()).then(|| CardLayout {
        columns: columns.unwrap_or_default(),
        rows: rows.unwrap_or_default(),
        order: 0,
    })
}

fn identified(label: String, id: String) -> Metadata {
    let mut metadata = metadata::from_label(label);
    if !id.is_empty() {
        metadata.identifier = id;
    }
    metadata
}

fn expression_label(value: &DataExpression) -> String {
    use crate::model::data_expression::Kind;
    if !value.label.is_empty() {
        return value.label.clone();
    }
    match value.kind.as_ref() {
        Some(Kind::Stream(field) | Kind::Record(field)) => field.field.clone(),
        Some(Kind::Transform(transform)) => transform.input.as_deref().map_or_else(|| "Value".into(), expression_label),
        Some(Kind::Aggregate(aggregate)) => aggregate.input.as_deref().map_or_else(|| "Value".into(), expression_label),
        Some(Kind::Arithmetic(arithmetic)) => arithmetic.left.as_deref().map_or_else(|| "Value".into(), expression_label),
        _ => "Value".into(),
    }
}

/* === Tests === */
