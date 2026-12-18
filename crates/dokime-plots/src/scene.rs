// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Lays a plot out and turns it into a list of drawing primitives in pixels.
//!
//! Nothing here knows a renderer: GPUI paints a scene today, and a canvas in the report can
//! paint the same list later. Text widths are estimated, since only a renderer can measure them;
//! renderers align text by its measured width.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use rayon::prelude::*;

use crate::color::{Color, Theme};
use crate::decimate::{self, Reduced};
use crate::model::{AxisKind, Column, Contour, Plot, TimeSeries, Trace, TraceAxis, Xy, XyStyle};
use crate::raster::{self, Dot, Raster, Shading};
use crate::ticks::{self, Tick};
use crate::view::{Extent, Range, Viewport};

const FONT: f32 = 11.0;
const TITLE_FONT: f32 = 13.0;
const ROW: f32 = 16.0;
const PAD: f32 = 8.0;
const LINE_WIDTH: f32 = 1.5;
const DOT_RADIUS: f32 = 1.6;
const COLOR_BAR: f32 = 10.0;
const LEGEND_ROWS: usize = 3;
const HOVER_REACH: f32 = 12.0;
/// Pixels between the vertices a path keeps; closer ones add tessellation without changing the line.
const PATH_SPACING: f32 = 1.5;

/// A rectangle in pixels from the scene's top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn contains(&self, point: [f32; 2]) -> bool {
        point[0] >= self.x && point[0] <= self.right() && point[1] >= self.y && point[1] <= self.bottom()
    }
}

/// Where text sits relative to its anchor along one direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

/// One line of text.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub at: [f32; 2],
    pub text: String,
    pub size: f32,
    pub color: Color,
    pub horizontal: Align,
    pub vertical: Align,
}

/// What a renderer draws, in pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Primitive {
    /// A stroked polyline; a `NaN` point breaks it.
    Line {
        points: Vec<[f32; 2]>,
        color: Color,
        width: f32,
    },
    /// A filled polygon.
    Fill {
        points: Vec<[f32; 2]>,
        color: Color,
    },
    Rect {
        rect: Rect,
        color: Color,
    },
    Dot {
        center: [f32; 2],
        radius: f32,
        color: Color,
    },
    /// A raster stretched over `rect`, its pixels at the scene's scale factor.
    Image {
        rect: Rect,
        raster: Arc<Raster>,
    },
    Text(Text),
}

/// A plot ready to paint: primitives under the data, the data clipped to `area`, and primitives over it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub area: Rect,
    pub under: Vec<Primitive>,
    pub data: Vec<Primitive>,
    pub over: Vec<Primitive>,
    /// Vertices and dots the data layer draws, for diagnostics.
    pub drawn: usize,
}

/// Keeps what the last frame computed from unchanged data: rasters, so a frame that only moves
/// the cursor reuses them, and column extents, so panning skips a pass over every point.
#[derive(Debug, Default)]
pub struct Cache {
    previous: HashMap<u64, Arc<Raster>>,
    current: HashMap<u64, Arc<Raster>>,
    previous_extents: HashMap<(usize, usize), Option<Range>>,
    extents: HashMap<(usize, usize), Option<Range>>,
}

impl Cache {
    fn begin(&mut self) {
        self.previous = std::mem::take(&mut self.current);
        self.previous_extents = std::mem::take(&mut self.extents);
    }

    /// A column's extent, computed once while the column lives. Columns are immutable shared
    /// slices, so their address and length identify their contents.
    fn extent(&mut self, column: &Column) -> Option<Range> {
        let key = (column.as_ptr() as usize, column.len());
        let range = match self.previous_extents.remove(&key) {
            Some(range) => range,
            None => extent(column),
        };
        self.extents.insert(key, range);
        range
    }

    fn raster(&mut self, key: u64, make: impl FnOnce() -> Raster) -> Arc<Raster> {
        let raster = self.previous.remove(&key).unwrap_or_else(|| Arc::new(make()));
        self.current.insert(key, raster.clone());
        raster
    }
}

/// Everything one frame of a plot depends on.
pub struct Frame<'a> {
    pub plot: &'a Plot,
    /// Updated to the ranges the frame shows.
    pub viewport: &'a mut Viewport,
    pub size: [f32; 2],
    /// Device pixels per pixel, for rasters.
    pub scale: f32,
    pub theme: &'a Theme,
    /// The cursor, in pixels, while it is over the plot.
    pub hover: Option<[f32; 2]>,
    /// Whole seconds the plot trails its sources, while that should show.
    pub lag: Option<u64>,
    pub cache: &'a mut Cache,
}

/// Lays out and draws one frame.
pub fn build(frame: Frame<'_>) -> Scene {
    frame.cache.begin();
    let mut scene = match frame.plot {
        Plot::TimeSeries(plot) => time_series(plot, frame),
        Plot::Xy(plot) => xy(plot, frame),
        Plot::Contour(plot) => contour(plot, frame),
    };
    scene.drawn = scene
        .data
        .iter()
        .map(|primitive| match primitive {
            Primitive::Line { points, .. } | Primitive::Fill { points, .. } => points.len(),
            _ => 1,
        })
        .sum();
    scene
}

/// The estimated width of `text` at `size`.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.6
}

/// Maps data values into the plot area.
#[derive(Clone, Copy)]
struct Mapping {
    area: Rect,
    x: Range,
    y: Range,
}

impl Mapping {
    fn sx(&self, value: f64) -> f32 {
        self.area.x + (self.x.fraction(value) * self.area.w as f64) as f32
    }

    fn sy(&self, value: f64) -> f32 {
        self.area.bottom() - (self.y.fraction(value) * self.area.h as f64) as f32
    }

    fn point(&self, x: f64, y: f64) -> [f32; 2] {
        [self.sx(x), self.sy(y)]
    }

    fn data_x(&self, pixel: f32) -> f64 {
        self.x.at(((pixel - self.area.x) / self.area.w) as f64)
    }

    fn data_y(&self, pixel: f32) -> f64 {
        self.y.at(((self.area.bottom() - pixel) / self.area.h) as f64)
    }
}

/// An entry in the legend, with the hovered value beside it.
struct Entry {
    label: String,
    color: Color,
    value: Option<String>,
}

/// The rows above the plot area: title, legend and axis labels.
struct Header {
    title: String,
    entries: Vec<Entry>,
    left_label: String,
    right_label: String,
}

/// Lays the header out across `width` and returns its height.
fn header(header: &Header, width: f32, theme: &Theme, over: &mut Vec<Primitive>) -> f32 {
    let mut y = PAD;
    if !header.title.is_empty() {
        over.push(text([PAD, y], &header.title, TITLE_FONT, theme.foreground, Align::Start, Align::Start));
        y += TITLE_FONT + 7.0;
    }
    if !header.entries.is_empty() {
        let (mut x, mut row) = (PAD, 0);
        for (index, entry) in header.entries.iter().enumerate() {
            let label = match &entry.value {
                Some(value) => format!("{} {value}", entry.label),
                None => entry.label.clone(),
            };
            let width_needed = 14.0 + text_width(&label, FONT);
            // The last row keeps room to say how many entries did not fit.
            let reserve = if row + 1 == LEGEND_ROWS && index + 1 < header.entries.len() { text_width("+999 more", FONT) } else { 0.0 };
            if x + width_needed + reserve > width - PAD && x > PAD {
                if row + 1 == LEGEND_ROWS {
                    let rest = format!("+{} more", header.entries.len() - index);
                    over.push(text([x, y + row as f32 * ROW], &rest, FONT, theme.muted, Align::Start, Align::Start));
                    break;
                }
                row += 1;
                x = PAD;
            }
            let top = y + row as f32 * ROW;
            over.push(Primitive::Rect {
                rect: Rect { x, y: top + 3.0, w: 9.0, h: 9.0 },
                color: entry.color,
            });
            over.push(text([x + 13.0, top], &label, FONT, theme.foreground, Align::Start, Align::Start));
            x += width_needed + 12.0;
        }
        y += (row + 1) as f32 * ROW;
    }
    if !(header.left_label.is_empty() && header.right_label.is_empty()) {
        y += 4.0;
        over.push(text([PAD, y], &header.left_label, FONT, theme.muted, Align::Start, Align::Start));
        over.push(text([width - PAD, y], &header.right_label, FONT, theme.muted, Align::End, Align::Start));
        y += ROW;
    }
    y + 4.0
}

fn text(at: [f32; 2], content: &str, size: f32, color: Color, horizontal: Align, vertical: Align) -> Primitive {
    Primitive::Text(Text {
        at,
        text: content.to_owned(),
        size,
        color,
        horizontal,
        vertical,
    })
}

/// The widest tick label, for a gutter.
fn gutter(ticks: &[Tick]) -> f32 {
    ticks.iter().map(|tick| text_width(&tick.label, FONT)).fold(0.0, f32::max)
}

/// Grid lines under the data, as one broken polyline.
fn grid_lines(mapping: &Mapping, x_ticks: &[Tick], y_ticks: &[Tick], theme: &Theme) -> Primitive {
    let area = mapping.area;
    let mut points = Vec::with_capacity((x_ticks.len() + y_ticks.len()) * 3);
    for tick in y_ticks {
        let y = mapping.sy(tick.value).round() + 0.5;
        points.extend([[area.x, y], [area.right(), y], [f32::NAN; 2]]);
    }
    for tick in x_ticks {
        let x = mapping.sx(tick.value).round() + 0.5;
        points.extend([[x, area.y], [x, area.bottom()], [f32::NAN; 2]]);
    }
    Primitive::Line { points, color: theme.grid, width: 1.0 }
}

/// Tick labels left of, right of, or below the area.
fn tick_labels(ticks: &[Tick], at: impl Fn(f64) -> [f32; 2], horizontal: Align, vertical: Align, theme: &Theme, over: &mut Vec<Primitive>) {
    for tick in ticks {
        over.push(text(at(tick.value), &tick.label, FONT, theme.muted, horizontal, vertical));
    }
}

/// A box of text lines near `anchor`, kept inside `bounds`.
fn tooltip(lines: &[String], anchor: [f32; 2], bounds: Rect, theme: &Theme, over: &mut Vec<Primitive>) {
    let width = lines.iter().map(|line| text_width(line, FONT)).fold(0.0, f32::max) + 12.0;
    let height = lines.len() as f32 * ROW + 6.0;
    let mut x = anchor[0] + 14.0;
    if x + width > bounds.right() {
        x = anchor[0] - 14.0 - width;
    }
    let y = (anchor[1] - height - 8.0).max(bounds.y);
    over.push(Primitive::Rect {
        rect: Rect { x, y, w: width, h: height },
        color: theme.background.with_alpha(0.92),
    });
    for (index, line) in lines.iter().enumerate() {
        over.push(text([x + 6.0, y + 3.0 + index as f32 * ROW], line, FONT, theme.foreground, Align::Start, Align::Start));
    }
}

/// The steady falling-behind notice in the area's top-right corner.
fn lag_notice(lag: Option<u64>, area: Rect, theme: &Theme, over: &mut Vec<Primitive>) {
    let Some(seconds) = lag else { return };
    let label = format!("Falling behind · {seconds} s");
    let width = text_width(&label, FONT) + 16.0;
    let rect = Rect {
        x: area.right() - width - 6.0,
        y: area.y + 6.0,
        w: width,
        h: ROW + 4.0,
    };
    over.push(Primitive::Rect {
        rect,
        color: theme.warning.with_alpha(0.16),
    });
    over.push(text([rect.x + 8.0, rect.y + 2.0], &label, FONT, theme.warning, Align::Start, Align::Start));
}

/// A colour bar with its ticks right of the area, in the gutter the caller reserved.
fn color_bar(shading: Shading, area: Rect, frame_scale: f32, cache: &mut Cache, theme: &Theme, over: &mut Vec<Primitive>) {
    let Shading { range, scale, levels } = shading;
    let rect = Rect {
        x: area.right() + PAD,
        y: area.y,
        w: COLOR_BAR,
        h: area.h,
    };
    let (width, height) = ((COLOR_BAR * frame_scale).ceil() as u32, (area.h * frame_scale).ceil().max(1.0) as u32);
    let key = hash((scale, levels, width, height, "bar"));
    let bar = cache.raster(key, || raster::color_bar(scale, levels, width, height));
    over.push(Primitive::Image { rect, raster: bar });
    let mapping = Mapping { area: rect, x: Range::UNIT, y: range };
    let ticks = ticks::ticks(range, (area.h / 40.0).max(2.0) as usize, AxisKind::Value);
    tick_labels(&ticks, |value| [rect.right() + 4.0, mapping.sy(value)], Align::Start, Align::Center, theme, over);
}

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn range_bits(range: Range) -> (u64, u64) {
    (range.min.to_bits(), range.max.to_bits())
}

/// The first and last finite values of an ascending column.
fn ends(column: &[f64]) -> Option<Range> {
    let first = column.iter().copied().find(|value| value.is_finite())?;
    let last = column.iter().rev().copied().find(|value| value.is_finite())?;
    Some(Range { min: first, max: last })
}

/// The range of a column, reduced in parallel.
fn extent(column: &[f64]) -> Option<Range> {
    column.par_chunks(1 << 16).filter_map(|chunk| Range::of(chunk.iter().copied())).reduce_with(Range::union)
}

fn union(a: Option<Range>, b: Option<Range>) -> Option<Range> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(b)),
        (a, b) => a.or(b),
    }
}

fn trace_color(trace: &Trace, index: usize, theme: &Theme) -> Color {
    trace.color.unwrap_or_else(|| theme.trace(index))
}

/// The area left after the header, the left gutter, the right gutter and the x axis.
fn area(size: [f32; 2], top: f32, left: f32, right: f32, bottom: f32) -> Rect {
    let x = PAD + left;
    Rect {
        x,
        y: top,
        w: (size[0] - x - right - PAD).max(1.0),
        h: (size[1] - top - bottom).max(1.0),
    }
}

// === Time Series === //

/// One trace reduced to its visible columns.
struct Reduction {
    line: Reduced,
    band: Option<(Reduced, Reduced)>,
}

fn time_series(plot: &TimeSeries, frame: Frame<'_>) -> Scene {
    let Frame { viewport, size, theme, hover, lag, .. } = frame;
    let mut over = Vec::new();
    let x_extent = plot.y.iter().map(|trace| ends(&trace.x)).fold(None, union);
    viewport.track_x(x_extent);

    // The gutters depend on the tick labels, which depend on the y ranges, which depend on what
    // the area shows; an estimated gutter breaks the cycle, and the columns tolerate the estimate.
    let has_right = plot.y.iter().any(|trace| trace.axis == TraceAxis::Right);
    let estimate = area(size, 60.0, 48.0, if has_right { 48.0 } else { 0.0 }, ROW + 4.0);
    let columns = estimate.w.max(1.0) as usize;
    let visible = viewport.x;
    let reductions: Vec<Reduction> = plot
        .y
        .par_iter()
        .map(|trace| Reduction {
            line: decimate::reduce(&trace.x, &trace.y, visible, columns),
            band: trace.band.as_ref().map(|band| {
                (decimate::reduce(&trace.x, &band.low, visible, columns), decimate::reduce(&trace.x, &band.high, visible, columns))
            }),
        })
        .collect();
    let mut seen = Extent::default();
    for (trace, reduction) in plot.y.iter().zip(&reductions) {
        let mut range = reduction.line.y_range();
        if let Some((low, high)) = &reduction.band {
            range = union(range, union(low.y_range(), high.y_range()));
        }
        match trace.axis {
            TraceAxis::Left => seen.y = union(seen.y, range),
            TraceAxis::Right => seen.right = union(seen.right, range),
        }
    }
    viewport.track_y(seen);

    // Hovered values fill the legend, so the cursor's x is needed before the header.
    let left_ticks = ticks::ticks(viewport.y, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
    let right_ticks =
        if has_right { ticks::ticks(viewport.right, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value) } else { Vec::new() };
    let left = gutter(&left_ticks) + 6.0;
    let right = if has_right { gutter(&right_ticks) + 6.0 } else { 0.0 };
    let provisional = area(size, estimate.y, left, right, ROW + 4.0);
    let hover_x = hover
        .filter(|point| point[0] >= provisional.x && point[0] <= provisional.right() && point[1] >= 0.0 && point[1] <= size[1])
        .map(|point| {
            Mapping {
                area: provisional,
                x: viewport.x,
                y: viewport.y,
            }
            .data_x(point[0])
        });
    let hovered: Vec<Option<(f64, f64)>> = plot.y.iter().map(|trace| hover_x.and_then(|x| nearest(trace, x))).collect();
    let span = viewport.y.span().max(viewport.right.span());
    let entries = plot
        .y
        .iter()
        .zip(&hovered)
        .enumerate()
        .map(|(index, (trace, point))| Entry {
            label: trace.label.clone(),
            color: trace_color(trace, index, theme),
            value: point.map(|(_, y)| ticks::readout(y, span, AxisKind::Value)),
        })
        .collect();
    let top = header(
        &Header {
            title: plot.title.clone(),
            entries,
            left_label: plot.y_label.clone(),
            right_label: plot.right_label.clone(),
        },
        size[0],
        theme,
        &mut over,
    );
    let area = area(size, top, left, right, ROW + 4.0);
    let mapping = Mapping { area, x: viewport.x, y: viewport.y };
    let right_mapping = Mapping { y: viewport.right, ..mapping };
    let x_ticks = ticks::ticks(viewport.x, (area.w / 90.0).max(2.0) as usize, plot.x_kind);

    let under = vec![grid_lines(&mapping, &x_ticks, &left_ticks, theme)];
    let mut data = Vec::new();
    for (index, (trace, reduction)) in plot.y.iter().zip(&reductions).enumerate() {
        let mapping = if trace.axis == TraceAxis::Right { &right_mapping } else { &mapping };
        let color = trace_color(trace, index, theme);
        if let Some((low, high)) = &reduction.band {
            data.extend(band(low, high, mapping, color.with_alpha(0.18)));
        }
        data.extend(series(&reduction.line, mapping, color));
    }

    tick_labels(&left_ticks, |value| [area.x - 6.0, mapping.sy(value)], Align::End, Align::Center, theme, &mut over);
    tick_labels(&right_ticks, |value| [area.right() + 6.0, right_mapping.sy(value)], Align::Start, Align::Center, theme, &mut over);
    tick_labels(&x_ticks, |value| [mapping.sx(value), area.bottom() + 4.0], Align::Center, Align::Start, theme, &mut over);
    if let Some(x) = hover_x {
        let pixel = mapping.sx(x);
        over.push(Primitive::Line {
            points: vec![[pixel, area.y], [pixel, area.bottom()]],
            color: theme.crosshair,
            width: 1.0,
        });
        for (index, (trace, point)) in plot.y.iter().zip(&hovered).enumerate() {
            let Some((x, y)) = *point else { continue };
            let mapping = if trace.axis == TraceAxis::Right { &right_mapping } else { &mapping };
            over.push(Primitive::Dot {
                center: mapping.point(x, y),
                radius: 3.5,
                color: trace_color(trace, index, theme),
            });
        }
        let label = ticks::readout(x, viewport.x.span(), plot.x_kind);
        let width = text_width(&label, FONT) + 10.0;
        let rect = Rect {
            x: pixel - width / 2.0,
            y: area.bottom() + 2.0,
            w: width,
            h: ROW,
        };
        over.push(Primitive::Rect { rect, color: theme.foreground });
        over.push(text([pixel, rect.y + 2.0], &label, FONT, theme.background, Align::Center, Align::Start));
    }
    lag_notice(lag, area, theme, &mut over);
    Scene { area, under, data, over, drawn: 0 }
}

/// The trace's point nearest `x`.
fn nearest(trace: &Trace, x: f64) -> Option<(f64, f64)> {
    let index = trace.x.partition_point(|value| *value < x);
    [index.checked_sub(1), Some(index)]
        .into_iter()
        .flatten()
        .filter(|index| *index < trace.x.len() && trace.y[*index].is_finite())
        .min_by(|a, b| (trace.x[*a] - x).abs().total_cmp(&(trace.x[*b] - x).abs()))
        .map(|index| (trace.x[index], trace.y[index]))
}

/// A reduced trace as lines where it is sparse and filled column spans where it is dense.
fn series(reduced: &Reduced, mapping: &Mapping, color: Color) -> Vec<Primitive> {
    match reduced {
        Reduced::Points(points) => {
            let points = points.iter().map(|[x, y]| if y.is_finite() { mapping.point(*x, *y) } else { [f32::NAN; 2] }).collect();
            vec![Primitive::Line { points, color, width: LINE_WIDTH }]
        }
        Reduced::Envelope(columns) => {
            // Adjacent columns overlap where the data is continuous, so the spans read as a line.
            let runs = columns.split(|column| column[1].is_nan());
            runs.filter(|run| !run.is_empty())
                .map(|run| {
                    let spans: Vec<(f32, f32, f32)> = run
                        .iter()
                        .map(|[x, low, high]| {
                            let (x, top, bottom) = (mapping.sx(*x), mapping.sy(*high), mapping.sy(*low));
                            let grow = ((LINE_WIDTH - (bottom - top)) / 2.0).max(0.0);
                            (x, top - grow, bottom + grow)
                        })
                        .collect();
                    polygon(&spans, color)
                })
                .collect()
        }
    }
}

/// The spread between a band's low and high reductions, as filled polygons.
fn band(low: &Reduced, high: &Reduced, mapping: &Mapping, color: Color) -> Vec<Primitive> {
    let column = |reduced: &Reduced, pick_high: bool| -> Vec<[f64; 2]> {
        match reduced {
            Reduced::Points(points) => points.clone(),
            Reduced::Envelope(columns) => columns.iter().map(|c| [c[0], if pick_high { c[2] } else { c[1] }]).collect(),
        }
    };
    let (low, high) = (column(low, false), column(high, true));
    let spans: Vec<(f32, f32, f32)> =
        low.iter().zip(&high).map(|(low, high)| (mapping.sx(low[0]), mapping.sy(high[1]), mapping.sy(low[1]))).collect();
    spans
        .split(|(_, top, bottom)| !(top.is_finite() && bottom.is_finite()))
        .filter(|run| run.len() > 1)
        .map(|run| polygon(run, color))
        .collect()
}

/// A polygon along the tops of `spans` and back along their bottoms.
fn polygon(spans: &[(f32, f32, f32)], color: Color) -> Primitive {
    let mut points = Vec::with_capacity(spans.len() * 2 + 2);
    if let [(x, top, bottom)] = spans {
        // A lone column still needs width to fill.
        points.extend([[x - 0.5, *top], [x + 0.5, *top], [x + 0.5, *bottom], [x - 0.5, *bottom]]);
    } else {
        points.extend(spans.iter().map(|(x, top, _)| [*x, *top]));
        points.extend(spans.iter().rev().map(|(x, _, bottom)| [*x, *bottom]));
    }
    Primitive::Fill { points, color }
}

// === XY and Trajectory === //

/// A trace's colour-by values and the range they span.
struct Coloring<'a> {
    values: &'a [f64],
    range: Range,
    table: Vec<[u8; 4]>,
}

/// Colour steps along a coloured path; each step is one polyline.
const PATH_STEPS: usize = 48;

impl Coloring<'_> {
    /// Where the point's value sits on the scale, from 0 to 1.
    fn fraction(&self, index: usize) -> Option<f64> {
        let value = *self.values.get(index)?;
        value.is_finite().then(|| if self.range.span() > 0.0 { self.range.fraction(value).clamp(0.0, 1.0) } else { 0.5 })
    }

    fn rgba(&self, index: usize) -> Option<[u8; 4]> {
        Some(self.table[(self.fraction(index)? * 255.0).round() as usize])
    }
}

/// A path coloured segment by segment: one polyline per colour step, its runs broken by `NaN`.
fn colored_path(kept: &[([f32; 2], usize)], coloring: &Coloring) -> Vec<Primitive> {
    let mut steps: Vec<Vec<[f32; 2]>> = vec![Vec::new(); PATH_STEPS];
    let mut current: Option<usize> = None;
    for pair in kept.windows(2) {
        let ((from, _), (to, index)) = (pair[0], pair[1]);
        let step = coloring.fraction(index).map(|t| (t * (PATH_STEPS - 1) as f64).round() as usize);
        let (Some(step), true) = (step, from[0].is_finite() && to[0].is_finite()) else {
            current = None;
            continue;
        };
        if current != Some(step) {
            if let Some(previous) = current {
                steps[previous].push([f32::NAN; 2]);
            }
            steps[step].push(from);
            current = Some(step);
        }
        steps[step].push(to);
    }
    steps
        .into_iter()
        .enumerate()
        .filter(|(_, points)| !points.is_empty())
        .map(|(step, points)| {
            let color = Color::from_rgba8(coloring.table[step * 255 / (PATH_STEPS - 1)]);
            Primitive::Line { points, color, width: LINE_WIDTH }
        })
        .collect()
}

fn xy(plot: &Xy, frame: Frame<'_>) -> Scene {
    let Frame {
        viewport,
        size,
        scale,
        theme,
        hover,
        lag,
        cache,
        ..
    } = frame;
    let mut over = Vec::new();
    let extents: Vec<(Option<Range>, Option<Range>)> =
        plot.y.iter().map(|trace| (cache.extent(&trace.x), cache.extent(&trace.y))).collect();
    let x_extent = extents.iter().map(|(x, _)| *x).fold(None, union);
    let y_extent = extents.iter().map(|(_, y)| *y).fold(None, union);
    viewport.fit(x_extent.map(|range| range.padded(0.03)), y_extent.map(|range| range.padded(0.05)));
    let colorings: Vec<Option<Coloring>> = plot
        .y
        .iter()
        .map(|trace| {
            trace.color_by.as_ref().map(|by| Coloring {
                values: &by.values,
                range: cache.extent(&by.values).unwrap_or(Range::UNIT),
                table: by.scale.table(256),
            })
        })
        .collect();
    // One colour bar serves the plot: the first trace's colour-by.
    let bar = plot.y.iter().zip(&colorings).find_map(|(trace, coloring)| Some((trace.color_by.as_ref()?, coloring.as_ref()?.range)));
    let entries = plot
        .y
        .iter()
        .enumerate()
        .map(|(index, trace)| Entry {
            label: trace.label.clone(),
            color: trace_color(trace, index, theme),
            value: None,
        })
        .collect();
    let right_label = bar.map(|(by, _)| by.label.clone()).unwrap_or_default();
    let top = header(
        &Header {
            title: plot.title.clone(),
            entries,
            left_label: plot.y_label.clone(),
            right_label,
        },
        size[0],
        theme,
        &mut over,
    );
    let estimate = area(size, top, 48.0, 0.0, ROW * 2.0 + 4.0);
    let y_ticks = ticks::ticks(viewport.y, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
    let bar_gutter = bar.map_or(0.0, |(_, range)| {
        let bar_ticks = ticks::ticks(range, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
        PAD + COLOR_BAR + 4.0 + gutter(&bar_ticks)
    });
    let area = area(size, top, gutter(&y_ticks) + 6.0, bar_gutter, ROW * 2.0 + 4.0);
    let mapping = Mapping { area, x: viewport.x, y: viewport.y };
    let x_ticks = ticks::ticks(viewport.x, (area.w / 90.0).max(2.0) as usize, AxisKind::Value);
    let under = vec![grid_lines(&mapping, &x_ticks, &y_ticks, theme)];

    let mut data = Vec::new();
    let mut dots = Vec::new();
    for (index, (trace, coloring)) in plot.y.iter().zip(&colorings).enumerate() {
        let color = trace_color(trace, index, theme);
        let rgba = color.to_rgba8();
        let device = |x: f64, y: f64| {
            let point = mapping.point(x, y);
            [(point[0] - area.x) * scale, (point[1] - area.y) * scale]
        };
        match plot.style {
            XyStyle::Points => {
                let visible: Vec<Dot> = (0..trace.x.len().min(trace.y.len()))
                    .into_par_iter()
                    .filter_map(|index| {
                        let (x, y) = (trace.x[index], trace.y[index]);
                        if !(x >= viewport.x.min && x <= viewport.x.max && y >= viewport.y.min && y <= viewport.y.max) {
                            return None;
                        }
                        let rgba = match coloring {
                            Some(coloring) => coloring.rgba(index)?,
                            None => rgba,
                        };
                        let [x, y] = device(x, y);
                        Some(Dot { x, y, rgba })
                    })
                    .collect();
                dots.extend(visible);
            }
            XyStyle::Trajectory => {
                let kept = decimate::thin_path(&trace.x, &trace.y, PATH_SPACING, |x, y| mapping.point(x, y));
                match coloring {
                    None => data.push(Primitive::Line {
                        points: kept.iter().map(|(point, _)| *point).collect(),
                        color,
                        width: LINE_WIDTH,
                    }),
                    Some(coloring) => data.extend(colored_path(&kept, coloring)),
                }
            }
        }
    }
    if !dots.is_empty() {
        let (width, height) = ((area.w * scale).ceil() as u32, (area.h * scale).ceil() as u32);
        let columns: Vec<_> = plot.y.iter().map(|trace| (trace.x.as_ptr(), trace.x.len(), trace.y.as_ptr())).collect();
        let key = hash((columns, range_bits(viewport.x), range_bits(viewport.y), width, height, plot.style as u8));
        let image = cache.raster(key, || raster::dots(&dots, DOT_RADIUS * scale, width, height));
        data.push(Primitive::Image { rect: area, raster: image });
    }

    tick_labels(&y_ticks, |value| [area.x - 6.0, mapping.sy(value)], Align::End, Align::Center, theme, &mut over);
    tick_labels(&x_ticks, |value| [mapping.sx(value), area.bottom() + 4.0], Align::Center, Align::Start, theme, &mut over);
    over.push(text([area.x + area.w / 2.0, area.bottom() + ROW + 4.0], &plot.x_label, FONT, theme.muted, Align::Center, Align::Start));
    if let Some((by, range)) = bar {
        color_bar(Shading { range, scale: by.scale, levels: 0 }, area, scale, cache, theme, &mut over);
    }
    if let Some(cursor) = hover.filter(|point| area.contains(*point)) {
        let hit = plot
            .y
            .iter()
            .enumerate()
            .filter_map(|(trace_index, trace)| {
                (0..trace.x.len().min(trace.y.len()))
                    .into_par_iter()
                    .filter(|index| trace.x[*index].is_finite() && trace.y[*index].is_finite())
                    .map(|index| {
                        let [x, y] = mapping.point(trace.x[index], trace.y[index]);
                        let distance = (x - cursor[0]).powi(2) + (y - cursor[1]).powi(2);
                        (distance, index)
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(distance, index)| (distance, trace_index, index))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(distance, ..)| *distance <= HOVER_REACH * HOVER_REACH);
        if let Some((_, trace_index, index)) = hit {
            let trace = &plot.y[trace_index];
            let (x, y) = (trace.x[index], trace.y[index]);
            let center = mapping.point(x, y);
            over.push(Primitive::Dot {
                center,
                radius: 4.0,
                color: trace_color(trace, trace_index, theme),
            });
            let mut lines = vec![
                trace.label.clone(),
                format!("{} {}", plot.x_label, ticks::readout(x, viewport.x.span(), AxisKind::Value)),
                format!("{} {}", plot.y_label, ticks::readout(y, viewport.y.span(), AxisKind::Value)),
            ];
            if let (Some(by), Some(coloring)) = (&trace.color_by, &colorings[trace_index]) {
                lines.push(format!("{} {}", by.label, ticks::readout(by.values[index], coloring.range.span(), AxisKind::Value)));
            }
            tooltip(&lines, center, area, theme, &mut over);
        }
    }
    lag_notice(lag, area, theme, &mut over);
    Scene { area, under, data, over, drawn: 0 }
}

// === Contour === //

fn contour(plot: &Contour, frame: Frame<'_>) -> Scene {
    let Frame {
        viewport,
        size,
        scale,
        theme,
        hover,
        lag,
        cache,
        ..
    } = frame;
    let grid = &plot.grid;
    let mut over = Vec::new();
    viewport.fit(ends(&grid.x), ends(&grid.y));
    let z = cache.extent(&grid.z).unwrap_or(Range::UNIT);
    let top = header(
        &Header {
            title: plot.title.clone(),
            entries: Vec::new(),
            left_label: plot.y_label.clone(),
            right_label: plot.z_label.clone(),
        },
        size[0],
        theme,
        &mut over,
    );
    let estimate = area(size, top, 48.0, 0.0, ROW * 2.0 + 4.0);
    let y_ticks = ticks::ticks(viewport.y, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
    let z_ticks = ticks::ticks(z, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
    let area = area(size, top, gutter(&y_ticks) + 6.0, PAD + COLOR_BAR + 4.0 + gutter(&z_ticks), ROW * 2.0 + 4.0);
    let mapping = Mapping { area, x: viewport.x, y: viewport.y };
    let x_ticks = ticks::ticks(viewport.x, (area.w / 90.0).max(2.0) as usize, AxisKind::Value);

    let (width, height) = ((area.w * scale).ceil() as u32, (area.h * scale).ceil() as u32);
    let key = hash((grid.z.as_ptr(), grid.z.len(), range_bits(viewport.x), range_bits(viewport.y), width, height, plot.scale, plot.levels));
    let shading = Shading {
        range: z,
        scale: plot.scale,
        levels: plot.levels,
    };
    let image = cache.raster(key, || raster::contour(grid, viewport.x, viewport.y, shading, width, height));
    let data = vec![Primitive::Image { rect: area, raster: image }];
    // Grid lines go over the fill, which would hide them.
    over.push(grid_lines(&mapping, &x_ticks, &y_ticks, theme));
    tick_labels(&y_ticks, |value| [area.x - 6.0, mapping.sy(value)], Align::End, Align::Center, theme, &mut over);
    tick_labels(&x_ticks, |value| [mapping.sx(value), area.bottom() + 4.0], Align::Center, Align::Start, theme, &mut over);
    over.push(text([area.x + area.w / 2.0, area.bottom() + ROW + 4.0], &plot.x_label, FONT, theme.muted, Align::Center, Align::Start));
    color_bar(shading, area, scale, cache, theme, &mut over);
    if let Some(cursor) = hover.filter(|point| area.contains(*point)) {
        let (x, y) = (mapping.data_x(cursor[0]), mapping.data_y(cursor[1]));
        if let Some(value) = raster::sample(grid, x, y) {
            let lines = [
                format!("{} {}", plot.x_label, ticks::readout(x, viewport.x.span(), AxisKind::Value)),
                format!("{} {}", plot.y_label, ticks::readout(y, viewport.y.span(), AxisKind::Value)),
                format!("{} {}", plot.z_label, ticks::readout(value, z.span(), AxisKind::Value)),
            ];
            tooltip(&lines, cursor, area, theme, &mut over);
        }
    }
    lag_notice(lag, area, theme, &mut over);
    Scene {
        area,
        under: Vec::new(),
        data,
        over,
        drawn: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorScale;
    use crate::model::{Band, Grid};
    use crate::view::Mode;

    fn frame<'a>(plot: &'a Plot, viewport: &'a mut Viewport, theme: &'a Theme, cache: &'a mut Cache, hover: Option<[f32; 2]>) -> Frame<'a> {
        Frame {
            plot,
            viewport,
            size: [800.0, 400.0],
            scale: 1.0,
            theme,
            hover,
            lag: Some(3),
            cache,
        }
    }

    fn sine(count: usize) -> Trace {
        let x: Vec<f64> = (0..count).map(|index| index as f64 * 0.01).collect();
        let y: Vec<f64> = x.iter().map(|x| x.sin()).collect();
        Trace {
            label: "Sine".into(),
            x: x.into(),
            y: y.into(),
            ..Trace::default()
        }
    }

    #[test]
    fn dense_time_series_draws_bounded_geometry() {
        let mut dense = sine(1_000_000);
        dense.band = Some(Band {
            low: dense.y.iter().map(|y| y - 0.1).collect(),
            high: dense.y.iter().map(|y| y + 0.1).collect(),
        });
        let right = Trace { axis: TraceAxis::Right, ..sine(500) };
        let plot = Plot::from(TimeSeries {
            title: "Supply".into(),
            y: vec![dense, right],
            ..TimeSeries::default()
        });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Fit);
        let scene = build(frame(&plot, &mut viewport, &theme, &mut cache, Some([400.0, 200.0])));
        assert!(scene.drawn < 10_000, "drew {} vertices", scene.drawn);
        assert!((viewport.x.max - 9_999.99).abs() < 1e-6);
        assert!(viewport.y.min < -1.1 && viewport.y.max > 1.1);
        let texts: Vec<&str> =
            scene.over.iter().filter_map(|p| if let Primitive::Text(t) = p { Some(t.text.as_str()) } else { None }).collect();
        assert!(texts.contains(&"Falling behind · 3 s"));
        assert!(texts.iter().any(|text| text.starts_with("Sine ")), "the legend shows hovered values: {texts:?}");
    }

    #[test]
    fn colour_by_points_draw_one_cached_raster() {
        let base = sine(10_000);
        let trace = Trace {
            color_by: Some(crate::model::ColorBy {
                label: "Speed".into(),
                values: base.x.clone(),
                scale: ColorScale::Inferno,
            }),
            ..base
        };
        let plot = Plot::from(Xy {
            y: vec![trace],
            x_label: "x".into(),
            y_label: "y".into(),
            ..Xy::default()
        });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Fit);
        let first = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        let second = build(frame(&plot, &mut viewport, &theme, &mut cache, Some([300.0, 200.0])));
        let image = |scene: &Scene| {
            scene.data.iter().find_map(|p| if let Primitive::Image { raster, .. } = p { Some(raster.clone()) } else { None })
        };
        assert!(Arc::ptr_eq(&image(&first).unwrap(), &image(&second).unwrap()));
    }

    #[test]
    fn contour_hover_reads_the_grid() {
        let grid = Grid {
            x: vec![0.0, 1.0].into(),
            y: vec![0.0, 1.0].into(),
            z: vec![0.0, 1.0, 0.0, 1.0].into(),
        };
        let plot = Plot::from(Contour {
            grid,
            z_label: "z".into(),
            ..Contour::default()
        });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Fit);
        let scene = build(frame(&plot, &mut viewport, &theme, &mut cache, Some([400.0, 200.0])));
        assert!(scene.over.iter().any(|p| matches!(p, Primitive::Text(t) if t.text.starts_with("z 0."))));
    }
}

#[cfg(test)]
mod timing {
    use super::*;
    use crate::color::ColorScale;
    use crate::model::ColorBy;
    use crate::view::Mode;

    #[test]
    #[ignore]
    fn scatter_frame_cost() {
        let n = 380_000;
        let x: Vec<f64> = (0..n).map(|i| ((i * 7919) % 10007) as f64 / 1000.0).collect();
        let y: Vec<f64> = (0..n).map(|i| ((i * 104729) % 10009) as f64 / 1000.0).collect();
        let trace = Trace {
            x: x.clone().into(),
            y: y.into(),
            color_by: Some(ColorBy {
                label: "c".into(),
                values: x.into(),
                scale: ColorScale::Viridis,
            }),
            ..Trace::default()
        };
        let plot = Plot::from(Xy { y: vec![trace], ..Xy::default() });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Fit);
        for hover in [None, Some([300.0, 200.0])] {
            for _ in 0..3 {
                viewport.pan(0.001, 0.0);
                let started = std::time::Instant::now();
                let _ = build(Frame {
                    plot: &plot,
                    viewport: &mut viewport,
                    size: [1100.0, 650.0],
                    scale: 1.0,
                    theme: &theme,
                    hover,
                    lag: None,
                    cache: &mut cache,
                });
                eprintln!("hover {:?}: {:?}", hover.is_some(), started.elapsed());
            }
        }
    }
}
