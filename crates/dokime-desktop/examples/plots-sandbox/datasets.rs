// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The sandbox's built-in datasets: generated, deterministic, and sized to stress the renderer.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::Duration;

use dokime_plots::*;
use rayon::prelude::*;

/// Every dataset the sandbox offers, in sidebar order.
pub const ALL: [Kind; 14] = [
    Kind::Telemetry,
    Kind::Dense,
    Kind::Steps,
    Kind::Lorenz,
    Kind::Clusters,
    Kind::Surfaces,
    Kind::Frequency,
    Kind::Interval,
    Kind::Histogram,
    Kind::Bars,
    Kind::Boxes,
    Kind::Pie,
    Kind::Strip,
    Kind::Grid,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Telemetry,
    Dense,
    Steps,
    Lorenz,
    Clusters,
    Surfaces,
    Frequency,
    Interval,
    Histogram,
    Bars,
    Boxes,
    Pie,
    Strip,
    Grid,
}

impl Kind {
    pub fn id(self) -> &'static str {
        match self {
            Kind::Telemetry => "telemetry",
            Kind::Dense => "dense",
            Kind::Steps => "steps",
            Kind::Lorenz => "lorenz",
            Kind::Clusters => "clusters",
            Kind::Frequency => "frequency",
            Kind::Interval => "interval",
            Kind::Histogram => "histogram",
            Kind::Bars => "bars",
            Kind::Boxes => "boxes",
            Kind::Pie => "pie",
            Kind::Strip => "strip",
            Kind::Grid => "grid",
            Kind::Surfaces => "surfaces",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Telemetry => "Live Telemetry",
            Kind::Dense => "Dense History",
            Kind::Steps => "Step Responses",
            Kind::Lorenz => "Lorenz Trajectory",
            Kind::Clusters => "Scatter Clusters",
            Kind::Frequency => "Frequency Series",
            Kind::Interval => "XY Interval",
            Kind::Histogram => "Histogram",
            Kind::Bars => "Bar Charts",
            Kind::Boxes => "Box Plot",
            Kind::Pie => "Donut",
            Kind::Strip => "Heat Strip",
            Kind::Grid => "Grid Chart",
            Kind::Surfaces => "Surfaces",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Kind::Telemetry => "500 Hz traces appended 10 times a second, left and right axes, a summary band and a lag report",
            Kind::Dense => "48 traces of 200000 points each, 9.6 million points in all",
            Kind::Steps => "Damped responses on an elapsed-time axis, one with a gap",
            Kind::Lorenz => "A path growing 10 times a second, coloured by speed",
            Kind::Clusters => "380000 points, coloured by distance from their centre",
            Kind::Frequency => "Log Frequency and Level",
            Kind::Interval => "Mean and Sigma Limits",
            Kind::Histogram => "Two Distributions",
            Kind::Bars => "Grouped, Stacked and Pareto",
            Kind::Boxes => "Quartiles and Outliers",
            Kind::Pie => "Share by Category",
            Kind::Strip => "Values by Channel",
            Kind::Grid => "Selected Frame and Highlight",
            Kind::Surfaces => "A 400 by 400 grid drawn as cells, and a ripple in 12 bands",
        }
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        ALL.into_iter().find(|kind| kind.id() == id)
    }
}

/// A dataset's plots and, for live ones, the generator that revises them.
pub struct Dataset {
    pub plots: Vec<(Plot, Viewport)>,
    pub live: Option<Live>,
}

pub fn load(kind: Kind) -> Dataset {
    match kind {
        Kind::Telemetry => {
            let live = Live::Telemetry(Telemetry::new());
            Dataset {
                plots: live.plots_with_viewports(),
                live: Some(live),
            }
        }
        Kind::Dense => Dataset {
            plots: vec![(dense(), Viewport::new(Mode::Fit))],
            live: None,
        },
        Kind::Steps => Dataset {
            plots: vec![(steps(), Viewport::new(Mode::Fit))],
            live: None,
        },
        Kind::Lorenz => {
            let live = Live::Lorenz(Lorenz::new());
            Dataset {
                plots: live.plots_with_viewports(),
                live: Some(live),
            }
        }
        Kind::Clusters => Dataset {
            plots: vec![(clusters(), Viewport::new(Mode::Fit))],
            live: None,
        },
        Kind::Frequency | Kind::Interval | Kind::Bars | Kind::Grid | Kind::Strip | Kind::Pie | Kind::Histogram | Kind::Boxes => Dataset {
            plots: examples(kind).into_iter().map(|p| (p, Viewport::new(Mode::Fit))).collect(),
            live: None,
        },
        Kind::Surfaces => Dataset {
            plots: surfaces().into_iter().map(|plot| (plot, Viewport::new(Mode::Fit))).collect(),
            live: None,
        },
    }
}

/// A dataset that grows while the sandbox runs.
pub enum Live {
    Telemetry(Telemetry),
    Lorenz(Lorenz),
}

impl Live {
    /// Advances by one tick and returns the new revision of each plot, with the simulated lag.
    pub fn tick(&mut self) -> (Vec<Plot>, Option<Duration>) {
        match self {
            Live::Telemetry(telemetry) => {
                telemetry.tick();
                (telemetry.plots(), telemetry.behind())
            }
            Live::Lorenz(lorenz) => {
                lorenz.tick();
                (vec![lorenz.plot()], None)
            }
        }
    }

    fn plots_with_viewports(&self) -> Vec<(Plot, Viewport)> {
        match self {
            Live::Telemetry(telemetry) => {
                telemetry.plots().into_iter().map(|plot| (plot, Viewport::new(Mode::Follow { span: 30.0 }))).collect()
            }
            Live::Lorenz(lorenz) => vec![(lorenz.plot(), Viewport::new(Mode::Fit))],
        }
    }
}

/// A small deterministic generator, so every run draws the same data.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Roughly normal, from the sum of uniforms.
    fn normal(&mut self) -> f64 {
        (0..4).map(|_| self.next()).sum::<f64>() - 2.0
    }
}

fn labels(x: &str, y: &str) -> Axes {
    Axes {
        x_label: x.into(),
        y_label: y.into(),
        ..Default::default()
    }
}

fn column(values: Vec<f64>) -> Column {
    Arc::from(values)
}

// === Live Telemetry === //

const RATE: f64 = 500.0;
const TICK: f64 = 0.1;
const KEEP: f64 = 120.0;
const SUMMARY: f64 = 1.0;

pub struct Telemetry {
    noise: Noise,
    t: Vec<f64>,
    rail_12: Vec<f64>,
    rail_5: Vec<f64>,
    current: Vec<f64>,
    summary_t: Vec<f64>,
    summary: [Vec<f64>; 3],
}

impl Telemetry {
    fn new() -> Telemetry {
        let mut telemetry = Telemetry {
            noise: Noise(0x9e37_79b9_7f4a_7c15),
            t: Vec::new(),
            rail_12: Vec::new(),
            rail_5: Vec::new(),
            current: Vec::new(),
            summary_t: Vec::new(),
            summary: [Vec::new(), Vec::new(), Vec::new()],
        };
        // Start with a minute of history, so the view has something to follow.
        for _ in 0..(60.0 / TICK) as usize {
            telemetry.tick();
        }
        telemetry
    }

    fn tick(&mut self) {
        let start = self.t.last().map_or(0.0, |last| last + 1.0 / RATE);
        let count = (RATE * TICK) as usize;
        for index in 0..count {
            let t = start + index as f64 / RATE;
            let load = 1.2 + 0.6 * (t * TAU / 20.0).sin() + 0.25 * (t * TAU / 7.0).sin();
            self.t.push(t);
            self.current.push(load + 0.02 * self.noise.normal());
            self.rail_12.push(12.0 - 0.08 * load + 0.015 * self.noise.normal() + 0.01 * (t * TAU * 50.0).sin());
            self.rail_5.push(5.0 - 0.03 * load + 0.01 * self.noise.normal());
        }
        // Keep a bounded window, as the host's live frames do.
        let keep_from = self.t.partition_point(|t| *t < start - KEEP);
        for column in [&mut self.t, &mut self.rail_12, &mut self.rail_5, &mut self.current] {
            column.drain(..keep_from);
        }
        // One summary window per second: mean, low and high of the 12 V rail.
        let window_end = (start / SUMMARY).floor() * SUMMARY;
        if self.summary_t.last().is_none_or(|last| *last + SUMMARY <= window_end) && window_end > 0.0 {
            let from = self.t.partition_point(|t| *t < window_end - SUMMARY);
            let to = self.t.partition_point(|t| *t < window_end);
            let values = &self.rail_12[from..to];
            if !values.is_empty() {
                self.summary_t.push(window_end - SUMMARY / 2.0);
                self.summary[0].push(values.iter().sum::<f64>() / values.len() as f64);
                self.summary[1].push(values.iter().copied().fold(f64::INFINITY, f64::min));
                self.summary[2].push(values.iter().copied().fold(f64::NEG_INFINITY, f64::max));
            }
        }
    }

    fn plots(&self) -> Vec<Plot> {
        let t = column(self.t.clone());
        let rails = TimeSeries {
            axes: labels("Elapsed Time", "Voltage [V]"),
            title: "Supply Rails".into(),
            x_kind: AxisKind::Elapsed,
            right_label: "Current [A]".into(),
            y: vec![
                Trace {
                    label: "12 V Rail".into(),
                    x: t.clone(),
                    y: column(self.rail_12.clone()),
                    ..Trace::default()
                },
                Trace {
                    label: "5 V Rail".into(),
                    x: t.clone(),
                    y: column(self.rail_5.clone()),
                    ..Trace::default()
                },
                Trace {
                    label: "Load Current".into(),
                    x: t,
                    y: column(self.current.clone()),
                    axis: TraceAxis::Right,
                    ..Trace::default()
                },
            ],
            ..Default::default()
        };
        let summary = TimeSeries {
            axes: labels("Elapsed Time", "Voltage [V]"),
            title: "12 V Rail, One-Second Summaries".into(),
            x_kind: AxisKind::Elapsed,
            right_label: String::new(),
            y: vec![Trace {
                label: "Mean".into(),
                x: column(self.summary_t.clone()),
                y: column(self.summary[0].clone()),
                band: Some(Band {
                    low: column(self.summary[1].clone()),
                    high: column(self.summary[2].clone()),
                }),
                ..Trace::default()
            }],
            ..Default::default()
        };
        vec![rails.into(), summary.into()]
    }

    /// The plot falls behind for ten seconds of every forty, to show the notice holding steady.
    fn behind(&self) -> Option<Duration> {
        let t = self.t.last().copied().unwrap_or_default();
        let phase = t % 40.0;
        (20.0..30.0).contains(&phase).then(|| Duration::from_secs_f64(1.5 + (phase - 20.0) * 0.4))
    }
}

// === Dense History === //

fn dense() -> Plot {
    const TRACES: usize = 48;
    const POINTS: usize = 200_000;
    let x = column((0..POINTS).map(|index| index as f64 * 0.01).collect());
    let y: Vec<Trace> = (0..TRACES)
        .into_par_iter()
        .map(|trace| {
            let mut noise = Noise(0x2545_f491_4f6c_dd1d ^ (trace as u64 + 1).wrapping_mul(0x9e37_79b9));
            let (offset, frequency) = (trace as f64 * 0.5, 0.02 + trace as f64 * 0.003);
            let mut drift = 0.0;
            let values = (0..POINTS)
                .map(|index| {
                    drift += noise.normal() * 0.01;
                    offset + (index as f64 * 0.01 * frequency * TAU).sin() * 0.2 + drift * 0.05 + noise.normal() * 0.03
                })
                .collect();
            Trace {
                label: format!("Channel {}", trace + 1),
                x: x.clone(),
                y: column(values),
                ..Trace::default()
            }
        })
        .collect();
    TimeSeries {
        axes: labels("Elapsed Time", "Signal"),
        title: "Channel History".into(),
        x_kind: AxisKind::Elapsed,
        y,
        ..TimeSeries::default()
    }
    .into()
}

// === Step Responses === //

fn steps() -> Plot {
    const POINTS: usize = 2_000;
    let x = column((0..POINTS).map(|index| index as f64 * 0.005).collect());
    let y = (0..8)
        .map(|index| {
            let damping = 0.1 + index as f64 * 0.12;
            let natural = 4.0 + index as f64 * 0.8;
            let damped = natural * (1.0 - damping * damping).max(0.01).sqrt();
            let values = x
                .iter()
                .map(|t| {
                    // The third response has a gap where its logger dropped out.
                    if index == 2 && (3.0..4.0).contains(t) {
                        return f64::NAN;
                    }
                    1.0 - (-damping * natural * t).exp() * ((damped * t).cos() + damping * natural / damped * (damped * t).sin())
                })
                .collect();
            Trace {
                label: format!("ζ = {damping:.2}"),
                x: x.clone(),
                y: column(values),
                ..Trace::default()
            }
        })
        .collect();
    TimeSeries {
        axes: labels("Elapsed Time", "Position"),
        title: "Step Responses".into(),
        x_kind: AxisKind::Elapsed,
        y,
        ..TimeSeries::default()
    }
    .into()
}

// === Lorenz Trajectory === //

const LORENZ_INITIAL: usize = 1_000_000;
const LORENZ_STEP: usize = 200;

pub struct Lorenz {
    state: [f64; 3],
    x: Vec<f64>,
    z: Vec<f64>,
    speed: Vec<f64>,
}

impl Lorenz {
    fn new() -> Lorenz {
        let mut lorenz = Lorenz {
            state: [1.0, 1.0, 1.0],
            x: Vec::new(),
            z: Vec::new(),
            speed: Vec::new(),
        };
        for _ in 0..LORENZ_INITIAL / LORENZ_STEP {
            lorenz.tick();
        }
        lorenz
    }

    fn tick(&mut self) {
        const DT: f64 = 0.004;
        for _ in 0..LORENZ_STEP {
            let [x, y, z] = self.state;
            let derivative = [10.0 * (y - x), x * (28.0 - z) - y, x * y - 8.0 / 3.0 * z];
            self.state = [x + derivative[0] * DT, y + derivative[1] * DT, z + derivative[2] * DT];
            self.x.push(self.state[0]);
            self.z.push(self.state[2]);
            self.speed.push(derivative.iter().map(|d| d * d).sum::<f64>().sqrt());
        }
    }

    fn plot(&self) -> Plot {
        Xy {
            axes: labels("X", "Z"),
            title: "Lorenz Attractor".into(),
            style: XyStyle::Trajectory,
            append_id: Some(1),
            times: (0..self.x.len()).map(|i| i as f64 * 0.004).collect(),
            y: vec![Trace {
                label: "Path".into(),
                x: column(self.x.clone()),
                y: column(self.z.clone()),
                color_by: Some(ColorBy {
                    label: "Speed".into(),
                    values: column(self.speed.clone()),
                    scale: ColorScale::Inferno,
                }),
                ..Trace::default()
            }],
            ..Default::default()
        }
        .into()
    }
}

// === Scatter Clusters === //

fn clusters() -> Plot {
    let mut traces: Vec<Trace> = [(0.0, 0.0, 1.0), (4.0, 2.5, 0.6), (-3.0, 3.5, 0.8)]
        .into_par_iter()
        .enumerate()
        .map(|(index, (cx, cy, spread))| {
            let mut noise = Noise(0x5851_f42d_4c95_7f2d ^ (index as u64 + 7));
            let (mut x, mut y, mut distance) = (Vec::new(), Vec::new(), Vec::new());
            for _ in 0..120_000 {
                let (dx, dy) = (noise.normal() * spread, noise.normal() * spread);
                x.push(cx + dx);
                y.push(cy + dy);
                distance.push((dx * dx + dy * dy).sqrt());
            }
            Trace {
                label: format!("Cluster {}", index + 1),
                x: column(x),
                y: column(y),
                color_by: Some(ColorBy {
                    label: "Distance".into(),
                    values: column(distance),
                    scale: ColorScale::Viridis,
                }),
                ..Trace::default()
            }
        })
        .collect();
    let mut noise = Noise(0xd1b5_4a32_d192_ed03);
    let (x, y): (Vec<f64>, Vec<f64>) = (0..20_000).map(|_| (noise.next() * 12.0 - 6.0, noise.next() * 9.0 - 2.0)).unzip();
    traces.insert(
        0,
        Trace {
            label: "Background".into(),
            color: Some(Theme::dark().muted.with_alpha(0.45)),
            x: column(x),
            y: column(y),
            ..Trace::default()
        },
    );
    Xy {
        axes: labels("Feature A", "Feature B"),
        title: "Clusters".into(),
        style: XyStyle::Points,
        y: traces,
        ..Default::default()
    }
    .into()
}

// === Surfaces === //

fn surfaces() -> Vec<Plot> {
    const SIZE: usize = 400;
    let axis = |min: f64, max: f64| column((0..=SIZE).map(|index| min + (max - min) * index as f64 / SIZE as f64).collect());
    let (x, y) = (axis(-3.0, 3.0), axis(-3.0, 3.0));
    let grid = |f: fn(f64, f64) -> f64| {
        let z: Vec<f64> = (0..SIZE * SIZE).into_par_iter().map(|index| f(x[index % SIZE], y[index / SIZE])).collect();
        Grid { x: x.clone(), y: y.clone(), z: column(z) }
    };
    let peaks = |x: f64, y: f64| {
        3.0 * (1.0 - x).powi(2) * (-(x * x) - (y + 1.0).powi(2)).exp()
            - 10.0 * (x / 5.0 - x.powi(3) - y.powi(5)) * (-(x * x) - y * y).exp()
            - 1.0 / 3.0 * (-(x + 1.0).powi(2) - y * y).exp()
    };
    let ripple = |x: f64, y: f64| {
        let r = (x * x + y * y).sqrt();
        (r * 4.0).sin() / (1.0 + r)
    };
    vec![
        Contour {
            title: "Peaks".into(),
            x_label: "X".into(),
            y_label: "Y".into(),
            z_label: "Height".into(),
            grid: grid(peaks),
            scale: ColorScale::Viridis,
            levels: 0,
            ..Default::default()
        }
        .into(),
        Contour {
            title: "Ripple".into(),
            x_label: "X".into(),
            y_label: "Y".into(),
            z_label: "Amplitude".into(),
            grid: grid(ripple),
            scale: ColorScale::Thermal,
            levels: 12,
            ..Default::default()
        }
        .into(),
    ]
}

fn examples(kind: Kind) -> Vec<Plot> {
    let categories: Vec<_> = ["Idle", "Ramp", "Hold", "Cool"].map(String::from).into();
    let series = vec![
        CategorySeries {
            label: "Channel A".into(),
            values: vec![4., 9., 2., 6.].into(),
        },
        CategorySeries {
            label: "Channel B".into(),
            values: vec![2., 5., 7., 3.].into(),
        },
    ];
    let title = kind.title().into();
    let plot = match kind {
        Kind::Frequency => FrequencySeries {
            title,
            axes: Axes {
                y_label: "Level".into(),

                log_x: true,
                log_y: true,
                y_unit: "V".into(),
                markers: vec![Marker {
                    x: 1000.,
                    label: "Peak".into(),
                    color: Color::hex(0xe59c41),
                }],
                ..Default::default()
            },
            style: LineStyle::LinePoints,
            y: vec![Trace {
                label: "Spectrum".into(),
                x: vec![10., 100., 1000., 10000.].into(),
                y: vec![0.1, 1., 8., 0.2].into(),
                ..Default::default()
            }],
        }
        .into(),
        Kind::Interval => XyInterval {
            title,
            axes: Axes {
                x_label: "Speed".into(),
                y_label: "Torque".into(),

                x_unit: "rpm".into(),
                y_unit: "Nm".into(),
                lines: vec![ReferenceLine {
                    value: 3.,
                    label: "Target".into(),
                    color: Color::hex(0xf0ad41),
                }],
                bands: vec![ReferenceBand {
                    min: 2.8,
                    max: 3.2,
                    label: "Tolerance".into(),
                    color: Color::hex(0x31bb85),
                }],
                ..Default::default()
            },
            y: vec![Trace {
                label: "Mean".into(),
                x: vec![500., 1000., 1500., 2000.].into(),
                y: vec![2., 3., 4., 3.].into(),
                band: Some(Band {
                    low: vec![1.5, 2.6, 3.3, 2.7].into(),
                    high: vec![2.5, 3.4, 4.7, 3.3].into(),
                }),
                ..Default::default()
            }],
        }
        .into(),
        Kind::Histogram => Histogram {
            title,
            x_label: "Amplitude".into(),
            series: series
                .iter()
                .map(|t| HistogramSeries {
                    label: t.label.clone(),
                    bins: t
                        .values
                        .iter()
                        .enumerate()
                        .map(|(i, v)| Bin {
                            lower: i as f64,
                            upper: i as f64 + 1.,
                            count: *v as u64,
                        })
                        .collect(),
                })
                .collect(),
            ..Default::default()
        }
        .into(),
        Kind::Bars => {
            return [Arrangement::Grouped, Arrangement::Stacked, Arrangement::Pareto]
                .map(|arrangement| {
                    Bar {
                        title: format!("{arrangement:?}"),
                        categories: categories.clone(),
                        series: series.clone(),
                        arrangement,
                        ..Default::default()
                    }
                    .into()
                })
                .into();
        }
        Kind::Boxes => BoxPlot {
            title,
            series: series
                .iter()
                .enumerate()
                .map(|(i, s)| BoxSummary {
                    label: s.label.clone(),
                    lower: 1.,
                    q1: 2.,
                    median: 3. + i as f64,
                    q3: 5.,
                    upper: 6.,
                    outliers: vec![8.].into(),
                })
                .collect(),
            ..Default::default()
        }
        .into(),
        Kind::Pie => Pie {
            title,
            hole: 0.52,
            slices: categories.into_iter().zip(series[0].values.iter()).map(|(label, &value)| Slice { label, value }).collect(),
        }
        .into(),
        Kind::Strip => HeatStrip {
            title,
            categories,
            series,
            scale: ColorScale::Viridis,
        }
        .into(),
        Kind::Grid => GridChart {
            title,
            rows: series.iter().map(|s| s.label.clone()).collect(),
            columns: categories,
            frames: vec![
                GridFrame::default(),
                GridFrame {
                    label: "Second Sample".into(),
                    values: vec![4., 9., 2., 6., 2., 5., f64::NAN, 3.].into(),
                    highlights: vec![Highlight { row: 0, column: 1, label: "Peak".into() }],
                },
            ],
            selected: 1,
            scale: ColorScale::Inferno,
        }
        .into(),
        _ => unreachable!(),
    };
    vec![plot]
}
