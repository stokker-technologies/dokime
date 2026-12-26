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
use crate::model::*;
use crate::raster::{self, Dot, Raster, Shading};
use crate::ticks::{self, Tick};
use crate::view::{Extent, Range, Viewport};
use frame::*;

mod bars;
mod distributions;
mod frame;
mod grid;
mod lines;
mod pie;
mod xy;

const FONT: f32 = 11.0;
const TITLE_FONT: f32 = 13.0;
const ROW: f32 = 16.0;
const PAD: f32 = 8.0;
const LINE_WIDTH: f32 = 1.5;
const DOT_RADIUS: f32 = 1.6;
const COLOR_BAR: f32 = 10.0;
const HOVER_REACH: f32 = 12.0;
/// Minimum spacing of trajectory vertices in logical pixels.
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
    /// A unit symbol drawn after the text, a space apart, in a fainter ink.
    pub unit: Option<(String, Color)>,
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

/// One trace as the legend shows it: its name, colour and the value under the cursor.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadoutEntry {
    pub label: String,
    pub color: Color,
    pub value: Option<String>,
}

/// What the cursor reads, for a host that shows it outside the plot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Readout {
    /// The cursor's x, formatted like the axis.
    pub x: Option<String>,
    pub entries: Vec<ReadoutEntry>,
}

/// A plot ready to paint: primitives under the data, the data clipped to `area`, and primitives over it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// The legend's entries and the cursor's reading, drawn or not.
    pub readout: Readout,
    /// Legend rectangles paired with trace keys.
    pub legend: Vec<(Rect, usize)>,
    pub area: Rect,
    pub under: Vec<Primitive>,
    pub data: Vec<Primitive>,
    pub over: Vec<Primitive>,
    /// Vertices and dots the data layer draws, for diagnostics.
    pub drawn: usize,
}

impl Rect {
    fn zoomed(self, k: f32) -> Rect {
        Rect {
            x: self.x * k,
            y: self.y * k,
            w: self.w * k,
            h: self.h * k,
        }
    }
}

impl Scene {
    fn zoom(&mut self, k: f32) {
        let point = |p: &mut [f32; 2]| *p = p.map(|v| v * k);
        self.area = self.area.zoomed(k);
        for (rect, _) in &mut self.legend {
            *rect = rect.zoomed(k);
        }
        for primitive in self.under.iter_mut().chain(&mut self.data).chain(&mut self.over) {
            match primitive {
                Primitive::Line { points, width, .. } => {
                    points.iter_mut().for_each(point);
                    *width *= k;
                }
                Primitive::Fill { points, .. } => points.iter_mut().for_each(point),
                Primitive::Rect { rect, .. } | Primitive::Image { rect, .. } => *rect = rect.zoomed(k),
                Primitive::Dot { center, radius, .. } => {
                    point(center);
                    *radius *= k;
                }
                Primitive::Text(text) => {
                    point(&mut text.at);
                    text.size *= k;
                }
            }
        }
    }
}

/// Keeps what the last frame computed from unchanged data: rasters, so a frame that only moves
/// the cursor reuses them, and column extents, so panning skips a pass over every point.
#[derive(Debug, Default)]
pub struct Cache {
    /// Formats epoch milliseconds in the viewer's time zone, optionally including the date.
    pub local_time: Option<fn(i64, bool) -> String>,
    cloud: Option<xy::Cloud>,
    columns: HashMap<usize, (Column, Column)>,
    previous_columns: HashMap<usize, (Column, Column)>,

    previous: HashMap<u64, Arc<Raster>>,
    current: HashMap<u64, Arc<Raster>>,
    previous_extents: HashMap<u64, Option<Range>>,
    extents: HashMap<u64, Option<Range>>,
}

impl Cache {
    fn begin(&mut self) {
        self.previous_columns = std::mem::take(&mut self.columns);
        self.previous = std::mem::take(&mut self.current);
        self.previous_extents = std::mem::take(&mut self.extents);
    }

    /// A column's extent, computed once while the column lives. Columns are immutable shared
    /// slices, so their address and length identify their contents.
    fn extent(&mut self, column: &Column) -> Option<Range> {
        self.cached_extent(hash((column.as_ptr(), column.len())), || extent(column))
    }

    fn cached_extent(&mut self, key: u64, compute: impl FnOnce() -> Option<Range>) -> Option<Range> {
        let range = self.previous_extents.remove(&key).unwrap_or_else(compute);
        self.extents.insert(key, range);
        range
    }

    fn project(&mut self, values: &Column, log: bool) -> Column {
        let key = values.as_ptr() as usize;
        let pair = self
            .columns
            .entry(key)
            .or_insert_with(|| self.previous_columns.remove(&key).unwrap_or_else(|| (values.clone(), Column::default())));
        if !log {
            return values.clone();
        }
        if pair.1.is_empty() {
            pair.1 = values.par_iter().map(|v| project(*v, true)).collect::<Vec<_>>().into();
        }
        pair.1.clone()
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
    /// How much larger than the plot's own sizes to draw text, strokes and hit areas, so a plot
    /// follows the interface's text size; 1 draws them as designed.
    pub zoom: f32,
    /// The cursor, in pixels, while it is over the plot.
    pub hover: Option<[f32; 2]>,
    /// Whole seconds the plot trails its sources, while that should show.
    pub lag: Option<u64>,
    pub cache: &'a mut Cache,
}

/// Lays out and draws one frame.
pub fn build(mut frame: Frame<'_>) -> Scene {
    let zoom = frame.zoom.max(0.25);
    if zoom != 1.0 {
        // Lay out on a smaller canvas, then draw it larger; rasters keep the device's resolution.
        frame.size = frame.size.map(|v| v / zoom);
        frame.hover = frame.hover.map(|p| p.map(|v| v / zoom));
        frame.scale *= zoom;
    }
    let mut scene = draw(frame);
    if zoom != 1.0 {
        scene.zoom(zoom);
    }
    scene
}

fn draw(frame: Frame<'_>) -> Scene {
    frame.cache.begin();
    if !matches!(frame.plot, Plot::Xy(_)) {
        frame.cache.cloud = None;
    }
    let mut scene = match frame.plot {
        Plot::TimeSeries(p) => lines::time_series(p, frame),
        Plot::FrequencySeries(p) => {
            let mut axes = p.axes.clone();
            axes.x_label = "Frequency".into();
            if axes.x_unit.is_empty() {
                axes.x_unit = "Hz".into();
            }
            lines::time_series(
                &TimeSeries {
                    title: p.title.clone(),
                    axes,
                    // A spectrum reads as bins, so its default line draws as bars.
                    style: if p.style == LineStyle::Line { LineStyle::Bars } else { p.style },
                    y: p.y.clone(),
                    ..Default::default()
                },
                frame,
            )
        }
        Plot::XyInterval(p) => lines::time_series(
            &TimeSeries {
                title: p.title.clone(),
                axes: p.axes.clone(),
                y: p.y.clone(),
                ..Default::default()
            },
            frame,
        ),
        Plot::Bar(p) => bars::bar(p, frame),
        Plot::BoxPlot(p) => distributions::boxes(p, frame),
        Plot::Histogram(p) => distributions::histogram(p, frame),
        Plot::HeatStrip(p) => grid::strip(p, frame),
        Plot::GridChart(p) => grid::chart(p, frame),
        Plot::Pie(p) => pie::pie(p, frame),
        Plot::Xy(plot) => xy::xy(plot, frame),
        Plot::Contour(plot) => grid::contour(plot, frame),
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
            zoom: 1.0,
            hover,
            lag: Some(3),
            cache,
        }
    }

    #[test]
    fn zoom_draws_text_and_hit_areas_larger_in_the_same_size() {
        let plot = Plot::from(TimeSeries {
            y: vec![sine(500), sine(400)],
            ..Default::default()
        });
        let theme = Theme::light();
        let (mut cache, mut view) = (Cache::default(), Viewport::new(Mode::Fit));
        let plain = build(frame(&plot, &mut view, &theme, &mut cache, None));
        let (mut cache, mut view) = (Cache::default(), Viewport::new(Mode::Fit));
        let zoomed = build(Frame {
            zoom: 1.5,
            ..frame(&plot, &mut view, &theme, &mut cache, None)
        });
        let largest = |scene: &Scene| {
            scene
                .under
                .iter()
                .chain(&scene.over)
                .filter_map(|p| if let Primitive::Text(t) = p { Some(t.size) } else { None })
                .fold(0f32, f32::max)
        };
        assert!((largest(&zoomed) - largest(&plain) * 1.5).abs() < 0.01);
        assert!(zoomed.area.right() <= 800.0 && zoomed.area.bottom() <= 400.0);
        assert!(zoomed.area.w < plain.area.w);
        let legend = |scene: &Scene| scene.legend.first().map_or(0.0, |(r, _)| r.h);
        assert!(legend(&zoomed) > legend(&plain));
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
    fn markers_stand_above_the_data_and_limits_in_it() {
        let (theme, mut cache, mut viewport) = (Theme::light(), Cache::default(), Viewport::new(Mode::Fit));
        let mut plot = Plot::TimeSeries(TimeSeries {
            y: vec![sine(1001)],
            ..Default::default()
        });
        let plain = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        let Plot::TimeSeries(series) = &mut plot else { unreachable!() };
        series.axes.markers = [(0., "First"), (0.01, "Adjacent"), (10., "Last")]
            .map(|(x, label)| Marker {
                x,
                label: label.into(),
                color: theme.foreground,
            })
            .into();
        series.axes.bands.push(ReferenceBand {
            min: 0.,
            max: 1.,
            label: "Nominal".into(),
            color: theme.foreground,
        });
        let marked = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        assert!(marked.area.y > plain.area.y + ROW);
        assert_eq!(marked.area.bottom(), plain.area.bottom());
        let mut labels = vec![];
        for item in marked.data.iter().chain(&marked.over) {
            if let Primitive::Text(t) = item
                && matches!(t.text.as_str(), "First" | "Adjacent" | "Last" | "Nominal")
            {
                if t.text == "Nominal" {
                    assert!(t.at[1] >= marked.area.y && t.at[1] + ROW <= marked.area.bottom());
                } else {
                    assert!(t.at[1] > plain.area.y && t.at[1] + t.size <= marked.area.y);
                }
                assert!(t.at[0] >= marked.area.x && t.at[0] + text_width(&t.text, t.size) <= marked.area.right());
                labels.push(t.text.as_str());
            }
        }
        assert_eq!(labels, ["Nominal", "First", "Last"]);
    }

    #[test]
    fn limit_labels_stand_on_a_backing_over_everything_in_the_area() {
        let theme = Theme::light();
        let band = |min, max, label: &str| ReferenceBand {
            min,
            max,
            label: label.into(),
            color: theme.foreground,
        };
        let plot = Plot::TimeSeries(TimeSeries {
            axes: Axes {
                bands: vec![band(-0.1, 0.1, "Tolerance"), band(5., 6., "Above"), band(-6., -5., "Below"), band(-6., -5.5, "Lowest")],
                lines: vec![ReferenceLine {
                    value: 0.1,
                    label: "Nominal".into(),
                    color: theme.foreground,
                }],
                markers: vec![Marker {
                    x: 0.1,
                    label: "Start".into(),
                    color: theme.foreground,
                }],
                ..Default::default()
            },
            y: vec![sine(1001)],
            ..Default::default()
        });
        let (mut cache, mut viewport) = (Cache::default(), Viewport::new(Mode::Fit));
        let scene = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        let first = scene.data.iter().position(|p| matches!(p, Primitive::Text(_))).unwrap() - 1;
        let mut rows: Vec<Rect> = vec![];
        for pair in scene.data[first..].chunks(2) {
            let [Primitive::Rect { rect, .. }, Primitive::Text(label)] = pair else { panic!("a label without its backing: {pair:?}") };
            assert!(rect.contains(label.at) && rect.right() >= label.at[0] + text_width(&label.text, label.size));
            assert!(rect.y >= scene.area.y && rect.bottom() <= scene.area.bottom(), "{} leaves the area", label.text);
            assert!(rows.iter().all(|other| rect.y >= other.bottom() || other.y >= rect.bottom()), "{} covers a label", label.text);
            rows.push(*rect);
        }
        assert_eq!(rows.len(), 5);
    }

    #[test]
    fn spectra_draw_bars_and_axis_units_apart() {
        let plot = Plot::from(FrequencySeries {
            axes: Axes {
                y_label: "Voltage".into(),
                y_unit: "V".into(),
                ..Default::default()
            },
            y: vec![Trace {
                x: vec![10., 20., 30.].into(),
                y: vec![1., 5., 2.].into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let (theme, mut cache, mut view) = (Theme::light(), Cache::default(), Viewport::new(Mode::Fit));
        let scene = build(frame(&plot, &mut view, &theme, &mut cache, None));
        assert_eq!(scene.data.iter().filter(|p| matches!(p, Primitive::Rect { .. })).count(), 3);
        let title = |name: &str| {
            scene.over.iter().find_map(|p| match p {
                Primitive::Text(t) if t.text == name => t.unit.as_ref().map(|(unit, _)| unit.clone()),
                _ => None,
            })
        };
        assert_eq!(title("Voltage").as_deref(), Some("V"));
        assert_eq!(title("Frequency").as_deref(), Some("Hz"));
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
        assert!(texts.contains(&"Falling Behind · 3 s"));
        assert!(texts.iter().any(|text| text.starts_with("Sine ")), "the legend shows hovered values: {texts:?}");

        // Measure the middle of each slope, excluding turning points and clipped ends.
        #[cfg(not(target_arch = "wasm32"))]
        for (width, periods) in [(480., 12.), (1024., 27.)] {
            let trace = Trace {
                x: (0..10001).map(|i| 1800000000. + i as f64 * periods / 10000.).collect(),
                y: (0..10001).map(|i| (i as f64 * periods * std::f64::consts::TAU / 10000.).sin()).collect(),
                color: Some(Color::hex(0xffffff)),
                ..Default::default()
            };
            let plot = Plot::from(TimeSeries { y: vec![trace], ..Default::default() });
            let size = [width, 240.];
            let mut view = Viewport::new(Mode::Fit);
            let mut scene = build(Frame {
                size,
                ..frame(&plot, &mut view, &theme, &mut cache, None)
            });
            scene.over.clear();
            scene.under.clear();
            let a = scene.area;
            for scale in [1., 1.25, 1.5, 2.] {
                let png = crate::export::png(&scene, size, scale, Color::hex(0), &[]).unwrap();
                let pixels = resvg::tiny_skia::Pixmap::decode_png(&png).unwrap();
                let mut ink = vec![0u64; periods as usize * 2 + 1];
                for y in (a.y * scale + a.h * scale * 0.25) as u32..((a.y + a.h * 0.75) * scale) as u32 {
                    for x in 0..pixels.width() {
                        let edge = (((x as f32 / scale - a.x) / a.w) * periods as f32 * 2.).round() as usize;
                        if edge > 0 && edge + 1 < ink.len() {
                            ink[edge] += pixels.pixel(x, y).unwrap().red() as u64;
                        }
                    }
                }
                let edges = &ink[1..ink.len() - 1];
                assert!(edges.iter().max().unwrap() * 100 < edges.iter().min().unwrap() * 115, "{width} {scale}: {edges:?}");
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn dense_ac_covers_the_raw_polyline() {
        let trace = Trace {
            x: (0..=45000).map(|i| i as f64 / 1000.).collect(),
            y: (0..=45000).map(|i| (i as f64 * std::f64::consts::TAU * 50. / 1000.).sin()).collect(),
            color: Some(Color::hex(0xffffff)),
            ..Default::default()
        };
        let plot = Plot::TimeSeries(TimeSeries {
            y: vec![trace.clone()],
            style: LineStyle::LinePoints,
            ..Default::default()
        });
        let (theme, mut cache, mut view) = (Theme::dark(), Cache::default(), Viewport::new(Mode::Fit));
        for width in [480., 927., 1280.] {
            let size = [width, 184.];
            for scale in [1., 1.25, 1.5, 2.] {
                let mut scene = build(Frame {
                    size,
                    scale,
                    ..frame(&plot, &mut view, &theme, &mut cache, None)
                });
                scene.over.clear();
                scene.under.clear();
                let map = Mapping { area: scene.area, x: view.x, y: view.y };
                let paint = |scene: &Scene| {
                    let png = crate::export::png(scene, size, scale, Color::hex(0), &[]).unwrap();
                    resvg::tiny_skia::Pixmap::decode_png(&png).unwrap()
                };
                let reduced = paint(&scene);
                scene.data = vec![Primitive::Line {
                    points: trace.x.iter().zip(trace.y.iter()).map(|(&x, &y)| map.point(x, y)).collect(),
                    color: trace.color.unwrap(),
                    width: LINE_WIDTH,
                }];
                let raw = paint(&scene);
                for x in (map.area.x * scale).ceil() as u32..(map.area.right() * scale) as u32 {
                    let ink = |p: &resvg::tiny_skia::Pixmap, y| p.pixel(x, y).unwrap().red() > 127;
                    let mut ys = (0..raw.height()).filter(|&y| ink(&raw, y));
                    let first = ys.next().unwrap();
                    let last = ys.next_back().unwrap();
                    for y in 0..raw.height() {
                        if y > first && y < last && ink(&raw, y) {
                            assert!(ink(&reduced, y), "slit at {width} × {scale} ({x},{y})");
                        }
                        if ink(&reduced, y) {
                            assert!(y + 1 >= first && y <= last + 1, "peak at {width} × {scale} ({x},{y}) raw {first}..{last}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn horizontal_selection_refits_xy_to_visible_points() {
        let trace = Trace {
            x: vec![0., 2., 1.].into(),
            y: vec![3., 100., 5.].into(),
            ..Default::default()
        };
        let plot = Plot::Xy(Xy { y: vec![trace], ..Default::default() });
        let (theme, mut cache, mut viewport) = (Theme::light(), Cache::default(), Viewport::new(Mode::Fit));
        build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        viewport.select(Range { min: 0., max: 0.6 }, Range::UNIT);
        build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        assert_eq!(viewport.y, Range { min: 3., max: 5. }.padded(0.05));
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
        let mut plot = Plot::from(Xy { y: vec![trace], ..Xy::default() });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Fit);
        let first = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        viewport.pan(0.1, 0.0);
        let second = build(frame(&plot, &mut viewport, &theme, &mut cache, Some([300.0, 200.0])));
        let image = |scene: &Scene| {
            scene.data.iter().find_map(|p| if let Primitive::Image { raster, .. } = p { Some(raster.clone()) } else { None })
        };
        assert!(Arc::ptr_eq(&image(&first).unwrap(), &image(&second).unwrap()));
        let Plot::Xy(xy) = &mut plot else { unreachable!() };
        xy.shown_until = Some(3);
        let cut = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        assert!(!Arc::ptr_eq(&image(&first).unwrap(), &image(&cut).unwrap()));
    }

    #[test]
    fn a_window_keeps_its_span_and_trails_playback() {
        let start = 1.77e9;
        let mut plot = Plot::from(Xy {
            y: vec![Trace {
                x: (0..100).map(|i| start + f64::from(i)).collect(),
                y: (0..100).map(f64::from).collect(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Last { span: 10. });
        for (shown, min) in [(1, 0.), (5, 0.), (51, 40.), (100, 89.)] {
            let Plot::Xy(xy) = &mut plot else { unreachable!() };
            xy.shown_until = Some(shown);
            build(frame(&plot, &mut viewport, &theme, &mut cache, None));
            assert_eq!((viewport.x.min - start, viewport.x.span()), (min, 10.));
        }
    }

    #[test]
    fn appended_trajectory_matches_a_fresh_path_and_preserves_the_old_frame() {
        let path = |values: &[f64]| {
            Plot::Xy(Xy {
                style: XyStyle::Trajectory,
                append_id: Some(7),
                y: vec![Trace {
                    x: values.into(),
                    y: vec![0., 1., 0.5, 0.8][..values.len()].into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        let (theme, mut cache, mut viewport) = (Theme::dark(), Cache::default(), Viewport::new(Mode::Fit));
        let draw = |plot: &Plot, viewport: &mut Viewport, cache: &mut Cache| {
            let scene = build(frame(plot, viewport, &theme, cache, None));
            let Primitive::Image { raster, .. } = &scene.data[0] else { unreachable!() };
            raster.clone()
        };
        let first = draw(&path(&[0., 1., 0.3]), &mut viewport, &mut cache);
        let next = path(&[0., 1., 0.3, 0.2]);
        let appended = draw(&next, &mut viewport, &mut cache);
        assert_ne!(first.rgba, appended.rgba);
        assert_eq!(appended, draw(&next, &mut viewport, &mut Cache::default()));
    }

    #[test]
    fn contour_hover_reads_the_grid() {
        let grid = Grid {
            x: vec![0.0, 1.0].into(),
            y: vec![0.0, 1.0].into(),
            z: vec![0.5].into(),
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

    #[test]
    fn hidden_trace_keeps_legend_key_and_leaves_fit() {
        let mut tall = sine(2);
        tall.y = vec![100., 200.].into();
        let plot = Plot::from(TimeSeries {
            y: vec![sine(10), tall],
            ..Default::default()
        });
        let (theme, mut cache) = (Theme::dark(), Cache::default());
        let mut viewport = Viewport::new(Mode::Fit);
        let before = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        let key = before.legend[1].1;
        assert!(viewport.y.max > 100.);
        viewport.hidden.toggle(key);
        let after = build(frame(&plot, &mut viewport, &theme, &mut cache, None));
        assert_eq!(after.legend[1].1, key);
        assert!(viewport.y.max < 2.);
    }
}
