// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Renderer-neutral plot scenes for desktop and HTML reports.

pub mod color;
pub mod decimate;
pub mod model;
pub mod raster;
pub mod scene;
pub mod ticks;
pub mod view;

pub use color::{Color, ColorScale, Theme};
pub use model::{AxisKind, Band, ColorBy, Column, Contour, Grid, Plot, TimeSeries, Trace, TraceAxis, Xy, XyStyle};
pub use view::{Lag, Mode, Range, Viewport};
