// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Dokime's plots: time series, XY and trajectory, and contour plots, drawn natively.
//!
//! The crate has two halves. The core ([`model`], [`view`], [`scene`] and the modules they use)
//! turns plot values into a renderer-neutral list of primitives and runs on every core. The
//! [`gpui`] half paints that list in a GPUI window and handles the pointer; another renderer,
//! such as a canvas in an HTML report, can paint the same scenes.

pub mod color;
pub mod decimate;
pub mod model;
pub mod raster;
pub mod scene;
pub mod ticks;
pub mod view;

#[cfg(feature = "gpui")]
pub mod gpui;

pub use color::{Color, ColorScale, Theme};
pub use model::{AxisKind, Band, ColorBy, Column, Contour, Grid, Plot, TimeSeries, Trace, TraceAxis, Xy, XyStyle};
pub use view::{Lag, Mode, Range, Viewport};
