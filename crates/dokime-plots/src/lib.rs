// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Dokime's 2D plots, independent of any renderer.
//!
//! Plot values ([`model`]) and a [`view`] become a [`scene`]: a list of primitives in pixels that
//! the desktop paints with GPUI and the HTML report paints on a canvas.

pub mod color;
pub mod decimate;
#[cfg(not(target_arch = "wasm32"))]
pub mod export;
pub mod glide;
pub mod legend;
pub mod model;
pub mod raster;
pub mod scene;
pub mod ticks;
pub mod view;

pub use color::{Color, ColorScale, Theme};
pub use model::*;
pub use view::{Lag, Mode, Range, Viewport};
