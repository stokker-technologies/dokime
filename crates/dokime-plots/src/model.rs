// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The plot values a caller composes: columns, traces and one value per plot kind. Plots name
//! their traces `y`, as the authoring SDKs do.
//!
//! Every value is plain data with named fields. Columns are shared slices, so a plot clones
//! cheaply and a live feed replaces a plot whole on each revision.

use std::sync::Arc;

use crate::color::{Color, ColorScale};

/// A column of numbers. `NaN` is a gap: lines break there and points are skipped.
pub type Column = Arc<[f64]>;

/// What an axis measures, which decides its ticks and labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AxisKind {
    #[default]
    Value,
    Count,
    /// Tick positions and viewport ranges use base-ten exponents.
    Log,
    /// Seconds counted from the start of the run.
    Elapsed,
}

/// The y axis a time-series trace is drawn against, as the SDKs name it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TraceAxis {
    #[default]
    Left,
    Right,
}

/// Points coloured by a value on a sequential scale.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorBy {
    pub label: String,
    /// One value per point of the trace.
    pub values: Column,
    pub scale: ColorScale,
}

/// A summary window's spread around a trace: the lowest and highest value each x stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub low: Column,
    pub high: Column,
}

/// One labelled series of points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub label: String,
    pub x: Column,
    pub y: Column,
    /// Lower and upper values at each sample or bin centre.
    pub band: Option<Band>,
    /// For ordered traces on a shared x axis.
    pub axis: TraceAxis,
    /// XY and trajectory only.
    pub color_by: Option<ColorBy>,
    /// A fixed colour; without one the theme's palette assigns it.
    pub color: Option<Color>,
}

/// Values over time, with traces on a left and an optional right y axis. Each trace's x must
/// be ascending, which lets the renderer find the visible points by bisection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimeSeries {
    pub axes: Axes,
    pub style: LineStyle,
    pub title: String,
    pub x_kind: AxisKind,
    pub right_label: String,
    pub y: Vec<Trace>,
}

/// How an XY plot draws its traces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum XyStyle {
    /// Each point on its own.
    #[default]
    Points,
    /// Points joined in order, as a path through the plane.
    Trajectory,
    LinePoints,
    Step,
}

/// One value against another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Xy {
    /// Identifies an append-only stream. Change it whenever any existing point or colour value changes.
    pub append_id: Option<u64>,
    pub axes: Axes,
    /// Ascending source seconds shared across traces. Empty uses sample positions.
    pub times: Column,
    /// Exclusive sample position in playback order.
    pub shown_until: Option<usize>,
    pub title: String,
    pub style: XyStyle,
    pub y: Vec<Trace>,
}

/// Ascending bin edges and row-major cell values. NaN marks invalid cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub x: Column,
    pub y: Column,
    pub z: Column,
}

/// A grid drawn as cells or interpolated, filled bands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contour {
    pub axes: Axes,
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub z_label: String,
    pub grid: Grid,
    pub scale: ColorScale,
    /// Zero draws cells; otherwise the value range splits into this many bands.
    pub levels: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineStyle {
    #[default]
    Line,
    Points,
    LinePoints,
    Step,
    /// A bar from zero to each value: a spectrum's bins.
    Bars,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Arrangement {
    #[default]
    Grouped,
    Stacked,
    Pareto,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceLine {
    pub value: f64,
    pub label: String,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceBand {
    pub min: f64,
    pub max: f64,
    pub label: String,
    pub color: Color,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub x: f64,
    pub label: String,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeAxis {
    pub zero: f64,
    pub epoch_offset: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Axes {
    pub time_origin: Option<TimeAxis>,
    pub count_y: bool,
    pub x_label: String,
    pub y_label: String,
    pub log_x: bool,
    pub log_y: bool,
    pub x_unit: String,
    pub y_unit: String,
    pub right_unit: String,
    pub lines: Vec<ReferenceLine>,
    pub bands: Vec<ReferenceBand>,
    pub markers: Vec<Marker>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrequencySeries {
    pub title: String,
    pub axes: Axes,
    pub style: LineStyle,
    pub y: Vec<Trace>,
}

/// Each trace holds bin centres, means and the lower and upper sigma limits in its band.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct XyInterval {
    pub title: String,
    pub axes: Axes,
    pub y: Vec<Trace>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bin {
    pub lower: f64,
    pub upper: f64,
    pub count: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistogramSeries {
    pub label: String,
    pub bins: Vec<Bin>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Histogram {
    pub labels: Vec<Vec<String>>,
    pub title: String,
    pub axes: Axes,
    pub x_label: String,
    pub series: Vec<HistogramSeries>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CategorySeries {
    pub label: String,
    pub values: Column,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub title: String,
    pub axes: Axes,
    pub y_label: String,
    pub categories: Vec<String>,
    pub series: Vec<CategorySeries>,
    pub arrangement: Arrangement,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxSummary {
    pub label: String,
    pub lower: f64,
    pub q1: f64,
    pub median: f64,
    pub q3: f64,
    pub upper: f64,
    pub outliers: Column,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxPlot {
    pub title: String,
    pub axes: Axes,
    pub y_label: String,
    pub series: Vec<BoxSummary>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slice {
    pub label: String,
    pub value: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pie {
    pub title: String,
    /// Fraction of the outer radius left open.
    pub hole: f32,
    pub slices: Vec<Slice>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeatStrip {
    pub title: String,
    pub categories: Vec<String>,
    pub series: Vec<CategorySeries>,
    pub scale: ColorScale,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Highlight {
    pub row: usize,
    pub column: usize,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GridLabel {
    Text(String),
    Local(i64),
}

impl Default for GridLabel {
    fn default() -> Self {
        Self::Text(String::new())
    }
}

impl From<&str> for GridLabel {
    fn from(label: &str) -> Self {
        Self::Text(label.into())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridFrame {
    pub label: GridLabel,
    /// Row-major cell values with NaN for missing cells.
    pub values: Column,
    pub highlights: Vec<Highlight>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GridChart {
    pub title: String,
    pub rows: Vec<String>,
    pub columns: Vec<String>,
    pub frames: Vec<GridFrame>,
    /// Zero-based frame position.
    pub selected: usize,
    pub scale: ColorScale,
}

/// Any plot the crate draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Plot {
    GridChart(GridChart),
    HeatStrip(HeatStrip),
    Pie(Pie),
    BoxPlot(BoxPlot),
    Bar(Bar),
    Histogram(Histogram),
    XyInterval(XyInterval),
    FrequencySeries(FrequencySeries),
    TimeSeries(TimeSeries),
    Xy(Xy),
    Contour(Contour),
}

impl Plot {
    /// The clock of a time axis: the epoch its times count from, if known. Plots with the same one
    /// share a cursor, wherever their labels start.
    pub fn clock(&self) -> Option<Option<f64>> {
        let epoch = |axes: &Axes| axes.time_origin.map(|origin| origin.epoch_offset);
        match self {
            Self::TimeSeries(plot) => Some(epoch(&plot.axes)),
            Self::Xy(plot) => epoch(&plot.axes).map(Some),
            Self::Contour(plot) => epoch(&plot.axes).map(Some),
            _ => None,
        }
    }

    pub fn navigable(&self) -> bool {
        matches!(
            self,
            Self::TimeSeries(_) | Self::FrequencySeries(_) | Self::XyInterval(_) | Self::Xy(_) | Self::Contour(_) | Self::Histogram(_)
        )
    }

    pub fn title(&self) -> &str {
        match self {
            Plot::TimeSeries(plot) => &plot.title,
            Plot::Xy(plot) => &plot.title,
            Plot::FrequencySeries(p) => &p.title,
            Plot::XyInterval(p) => &p.title,
            Plot::Histogram(p) => &p.title,
            Plot::Bar(p) => &p.title,
            Plot::BoxPlot(p) => &p.title,
            Plot::Pie(p) => &p.title,
            Plot::HeatStrip(p) => &p.title,
            Plot::GridChart(p) => &p.title,
            Plot::Contour(plot) => &plot.title,
        }
    }

    pub fn title_mut(&mut self) -> &mut String {
        match self {
            Plot::TimeSeries(plot) => &mut plot.title,
            Plot::Xy(plot) => &mut plot.title,
            Plot::FrequencySeries(p) => &mut p.title,
            Plot::XyInterval(p) => &mut p.title,
            Plot::Histogram(p) => &mut p.title,
            Plot::Bar(p) => &mut p.title,
            Plot::BoxPlot(p) => &mut p.title,
            Plot::Pie(p) => &mut p.title,
            Plot::HeatStrip(p) => &mut p.title,
            Plot::GridChart(p) => &mut p.title,
            Plot::Contour(plot) => &mut plot.title,
        }
    }

    /// The number of stored points, for diagnostics.
    pub fn point_count(&self) -> usize {
        match self {
            Plot::TimeSeries(TimeSeries { y, .. }) | Plot::Xy(Xy { y, .. }) => y.iter().map(|trace| trace.y.len()).sum(),
            Plot::FrequencySeries(p) => p.y.iter().map(|t| t.y.len()).sum(),
            Plot::XyInterval(p) => p.y.iter().map(|t| t.y.len()).sum(),
            Plot::Histogram(p) => p.series.iter().map(|t| t.bins.len()).sum(),
            Plot::Bar(p) => p.series.iter().map(|t| t.values.len()).sum(),
            Plot::BoxPlot(p) => p.series.len(),
            Plot::Pie(p) => p.slices.len(),
            Plot::HeatStrip(p) => p.series.iter().map(|t| t.values.len()).sum(),
            Plot::GridChart(p) => p.frames.get(p.selected).map_or(0, |f| f.values.len()),
            Plot::Contour(plot) => plot.grid.z.len(),
        }
    }
}

impl From<TimeSeries> for Plot {
    fn from(plot: TimeSeries) -> Plot {
        Plot::TimeSeries(plot)
    }
}

impl From<Xy> for Plot {
    fn from(plot: Xy) -> Plot {
        Plot::Xy(plot)
    }
}

impl From<Contour> for Plot {
    fn from(plot: Contour) -> Plot {
        Plot::Contour(plot)
    }
}

impl From<FrequencySeries> for Plot {
    fn from(p: FrequencySeries) -> Self {
        Self::FrequencySeries(p)
    }
}

impl From<XyInterval> for Plot {
    fn from(p: XyInterval) -> Self {
        Self::XyInterval(p)
    }
}

impl From<Histogram> for Plot {
    fn from(p: Histogram) -> Self {
        Self::Histogram(p)
    }
}

impl From<Bar> for Plot {
    fn from(p: Bar) -> Self {
        Self::Bar(p)
    }
}

impl From<BoxPlot> for Plot {
    fn from(p: BoxPlot) -> Self {
        Self::BoxPlot(p)
    }
}

impl From<Pie> for Plot {
    fn from(p: Pie) -> Self {
        Self::Pie(p)
    }
}

impl From<HeatStrip> for Plot {
    fn from(p: HeatStrip) -> Self {
        Self::HeatStrip(p)
    }
}

impl From<GridChart> for Plot {
    fn from(p: GridChart) -> Self {
        Self::GridChart(p)
    }
}
