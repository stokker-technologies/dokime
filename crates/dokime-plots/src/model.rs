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
    /// Seconds counted from the start of the run, labelled as a clock.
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
    /// Shades the spread a summarised trace stands for; time series only.
    pub band: Option<Band>,
    /// Time series only.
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
    pub title: String,
    pub x_kind: AxisKind,
    pub y_label: String,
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
}

/// One value against another.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Xy {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub style: XyStyle,
    pub y: Vec<Trace>,
}

/// Values on a regular grid: `z` holds one row of `x.len()` values per entry of `y`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    pub x: Column,
    pub y: Column,
    pub z: Column,
}

/// A grid shaded by value, smoothly or in `levels` bands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contour {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub z_label: String,
    pub grid: Grid,
    pub scale: ColorScale,
    /// Zero shades smoothly; otherwise the value range splits into this many bands.
    pub levels: usize,
}

/// Any plot the crate draws.
#[derive(Clone, Debug, PartialEq)]
pub enum Plot {
    TimeSeries(TimeSeries),
    Xy(Xy),
    Contour(Contour),
}

impl Plot {
    pub fn title(&self) -> &str {
        match self {
            Plot::TimeSeries(plot) => &plot.title,
            Plot::Xy(plot) => &plot.title,
            Plot::Contour(plot) => &plot.title,
        }
    }

    /// The number of stored points, for diagnostics.
    pub fn point_count(&self) -> usize {
        match self {
            Plot::TimeSeries(TimeSeries { y, .. }) | Plot::Xy(Xy { y, .. }) => y.iter().map(|trace| trace.y.len()).sum(),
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
