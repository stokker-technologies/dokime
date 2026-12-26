// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Images drawn on the CPU across every core: contour fills, scatter points and colour bars.
//! A renderer uploads each as one texture, which keeps the GPU's work independent of point counts.

use rayon::prelude::*;

use crate::color::ColorScale;
use crate::model::Grid;
use crate::view::Range;

/// Rows each parallel task draws.
const BAND_ROWS: usize = 4;

/// Entries in a colour scale's lookup table.
const TABLE: usize = 256;

/// Straight RGBA pixels, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One point to draw into a raster, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dot {
    pub x: f32,
    pub y: f32,
    pub rgba: [u8; 4],
}

/// How values map onto colours: `range` spans the scale, and `levels` above zero quantise it into bands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shading {
    pub range: Range,
    pub scale: ColorScale,
    pub levels: usize,
}

#[derive(Clone, Copy)]
pub(crate) struct Segment {
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub rgba: [u8; 4],
}

const ROWS: usize = 32;

pub(crate) struct Strokes {
    bands: Vec<Vec<Segment>>,
    reach: f32,
}

impl Strokes {
    pub(crate) fn new(height: u32, scale: f32) -> Self {
        Self {
            bands: vec![Vec::new(); (height as usize).div_ceil(ROWS)],
            reach: 2. * scale + 1.,
        }
    }
    pub(crate) fn push(&mut self, s: Segment) {
        let first = ((s.a[1].min(s.b[1]) - self.reach) as usize / ROWS).min(self.bands.len() - 1);
        let last = ((s.a[1].max(s.b[1]) + self.reach) as usize / ROWS).min(self.bands.len() - 1);
        for band in &mut self.bands[first..=last] {
            band.push(s);
        }
    }
}

impl Raster {
    /// Each band paints its segments in source order, including strokes crossing its edge.
    pub(crate) fn strokes(&mut self, chunks: &[&Strokes], scale: f32) {
        let (width, height) = (self.width, self.height);
        self.rgba.par_chunks_mut(width as usize * 4 * ROWS).enumerate().for_each(|(row, pixels)| {
            let top = (row * ROWS) as u32;
            let bottom = (top + ROWS as u32).min(height);
            for &Segment { mut a, mut b, rgba: color } in chunks.iter().flat_map(|chunk| &chunk.bands[row]) {
                let steep = (a[1] - b[1]).abs() > (a[0] - b[0]).abs();
                if steep {
                    a.swap(0, 1);
                    b.swap(0, 1);
                }
                if a[0] > b[0] {
                    std::mem::swap(&mut a, &mut b);
                }
                let (w, h) = if steep { (height, width) } else { (width, height) };
                if b[0] < 0. || a[0] >= w as f32 {
                    continue;
                }
                let slope = (b[1] - a[1]) / (b[0] - a[0]).max(0.001);
                let reach = 0.5 + 0.75 * scale * (slope * slope + 1.).sqrt();
                let (start, end) = if steep { (top, bottom) } else { (0, w) };
                for i in (a[0] as u32).max(start)..=(b[0] as u32).min(end - 1) {
                    let y = a[1] + (i as f32 + 0.5 - a[0]) * slope;
                    for j in (y - reach) as u32..=((y + reach) as u32).min(h - 1) {
                        let (x, y_pixel) = if steep { (j, i) } else { (i, j) };
                        if !(top..bottom).contains(&y_pixel) {
                            continue;
                        }
                        let offset = ((y_pixel - top) * width + x) as usize * 4;
                        blend(&mut pixels[offset..offset + 4], color, (reach - (j as f32 + 0.5 - y).abs()).clamp(0., 1.));
                    }
                }
            }
        });
    }
}

/// Shades `grid` over the `x` and `y` ranges a `width` by `height` image shows.
pub fn contour(grid: &Grid, x: Range, y: Range, shading: Shading, width: u32, height: u32) -> Raster {
    let Shading { range: z, scale, levels } = shading;
    let (columns, rows) = (grid.x.len(), grid.y.len());
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    if columns < 2 || rows < 2 || grid.z.len() < (columns - 1) * (rows - 1) || width == 0 || height == 0 {
        return Raster { width, height, rgba };
    }
    let table = scale.table(TABLE);
    // Each pixel column's grid cell and the fraction across it, found once for every row.
    let cells = |axis: &[f64], range: Range, count: u32, flip: bool| -> Vec<Option<(usize, f64)>> {
        (0..count)
            .map(|pixel| {
                let fraction = (pixel as f64 + 0.5) / count as f64;
                let value = range.at(if flip { 1.0 - fraction } else { fraction });
                let index = axis.partition_point(|edge| !edge.is_finite() || *edge <= value);
                if index == 0 || index >= axis.len() {
                    return None;
                }
                let (low, high) = (axis[index - 1], axis[index]);
                Some((index - 1, (value - low) / (high - low)))
            })
            .collect()
    };
    let across = cells(&grid.x, x, width, false);
    let down = cells(&grid.y, y, height, true);
    let span = z.span();
    let shade = |value: f64| -> [u8; 4] {
        if !value.is_finite() {
            return [0; 4];
        }
        let mut t = if span > 0.0 { z.fraction(value).clamp(0.0, 1.0) } else { 0.5 };
        if levels > 0 {
            t = (((t * levels as f64).floor().min(levels as f64 - 1.0) + 0.5) / levels as f64).clamp(0.0, 1.0);
        }
        table[(t * (TABLE - 1) as f64).round() as usize]
    };

    rgba.par_chunks_mut(width as usize * 4).zip(down.par_iter()).for_each(|(row, cell)| {
        let Some((j, fy)) = *cell else { return };
        for (pixel, cell) in row.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
            let Some((i, fx)) = *cell else { continue };
            if let Some(value) = value(grid, i, j, fx, fy, levels > 0) {
                *pixel = shade(value);
            }
        }
    });
    Raster { width, height, rgba }
}

fn value(grid: &Grid, i: usize, j: usize, fx: f64, fy: f64, bands: bool) -> Option<f64> {
    let w = grid.x.len() - 1;
    let v = *grid.z.get(j * w + i)?;
    if !v.is_finite() {
        return None;
    }
    if !bands {
        return Some(v);
    }
    let neighbour = |k: usize, f: f64, n: usize| if f < 0.5 { k.saturating_sub(1) } else { (k + 1).min(n - 1) };
    let x = neighbour(i, fx, w);
    let y = neighbour(j, fy, grid.y.len() - 1);
    let at = |i: usize, j: usize| grid.z.get(j * w + i).copied().filter(|v: &f64| v.is_finite()).unwrap_or(v);
    let (u, t) = ((fx - 0.5).abs(), (fy - 0.5).abs());
    Some((v * (1. - u) + at(x, j) * u) * (1. - t) + (at(i, y) * (1. - u) + at(x, y) * u) * t)
}

/// The bin containing the cursor, with internal edges belonging to the next bin.
pub fn sample(grid: &Grid, x: f64, y: f64) -> Option<f64> {
    let locate = |axis: &[f64], v: f64| {
        let k = axis.partition_point(|e| !e.is_finite() || *e <= v);
        (k > 0 && k < axis.len()).then(|| k - 1)
    };
    value(grid, locate(&grid.x, x)?, locate(&grid.y, y)?, 0., 0., false)
}

/// Sub-pixel positions a dot's stamp is precomputed for, along each axis.
const STAMP_STEPS: usize = 4;

/// Draws anti-aliased discs of `radius` pixels, later dots over earlier ones. Dots are sorted
/// into bands of rows first, and each band is drawn on its own core; each dot copies a coverage
/// stamp precomputed for its sub-pixel position.
pub fn dots(dots: &[Dot], radius: f32, width: u32, height: u32) -> Raster {
    let stride = width as usize * 4;
    let mut rgba = vec![0u8; stride * height as usize];
    let reach = radius + 0.5;
    let side = (2.0 * reach).ceil() as usize + 1;
    let stamps: Vec<Vec<f32>> = (0..STAMP_STEPS * STAMP_STEPS)
        .map(|stamp| {
            let (fx, fy) = ((stamp % STAMP_STEPS) as f32 / STAMP_STEPS as f32, (stamp / STAMP_STEPS) as f32 / STAMP_STEPS as f32);
            (0..side * side)
                .map(|cell| {
                    let (dx, dy) = ((cell % side) as f32 + 0.5 - reach - fx, (cell / side) as f32 + 0.5 - reach - fy);
                    (reach - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0)
                })
                .collect()
        })
        .collect();
    let bands = (height as usize).div_ceil(BAND_ROWS);
    let mut members: Vec<Vec<u32>> = vec![Vec::new(); bands];
    for (index, dot) in dots.iter().enumerate() {
        let first = ((dot.y - reach).max(0.0) as usize / BAND_ROWS).min(bands.saturating_sub(1));
        let last = ((dot.y + reach).max(0.0) as usize / BAND_ROWS).min(bands.saturating_sub(1));
        for band in &mut members[first..=last] {
            band.push(index as u32);
        }
    }
    rgba.par_chunks_mut(stride * BAND_ROWS).zip(members.par_iter()).enumerate().for_each(|(band, (pixels, members))| {
        let top = (band * BAND_ROWS) as i64;
        let bottom = top + (pixels.len() / stride.max(1)) as i64;
        for dot in members.iter().map(|index| &dots[*index as usize]) {
            let (left, upper) = (dot.x - reach, dot.y - reach);
            let (x0, y0) = (left.floor() as i64, upper.floor() as i64);
            let quantize = |fraction: f32| ((fraction * STAMP_STEPS as f32) as usize).min(STAMP_STEPS - 1);
            let stamp = &stamps[quantize(upper - y0 as f32) * STAMP_STEPS + quantize(left - x0 as f32)];
            for row in 0..side as i64 {
                let py = y0 + row;
                if py < top || py >= bottom {
                    continue;
                }
                for column in 0..side as i64 {
                    let px = x0 + column;
                    let coverage = stamp[row as usize * side + column as usize];
                    if px < 0 || px >= width as i64 || coverage <= 0.0 {
                        continue;
                    }
                    let offset = (py - top) as usize * stride + px as usize * 4;
                    blend(&mut pixels[offset..offset + 4], dot.rgba, coverage);
                }
            }
        }
    });
    Raster { width, height, rgba }
}

/// A vertical colour bar, highest values at the top, in `levels` bands when above zero.
pub fn color_bar(scale: ColorScale, levels: usize, width: u32, height: u32) -> Raster {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for row in 0..height {
        let mut t = 1.0 - (row as f64 + 0.5) / height as f64;
        if levels > 0 {
            t = ((t * levels as f64).floor().min(levels as f64 - 1.0) + 0.5) / levels as f64;
        }
        let color = scale.at(t).to_rgba8();
        for _ in 0..width {
            rgba.extend_from_slice(&color);
        }
    }
    Raster { width, height, rgba }
}

/// Composites `source` over `target` at `coverage`, in straight alpha.
fn blend(target: &mut [u8], source: [u8; 4], coverage: f32) {
    if coverage <= 0. {
        return;
    }
    if coverage >= 1. && source[3] == 255 {
        target.copy_from_slice(&source);
        return;
    }
    let alpha = source[3] as f32 / 255.0 * coverage;
    let below = target[3] as f32 / 255.0;
    let out = alpha + below * (1.0 - alpha);
    if out <= 0.0 {
        return;
    }
    for channel in 0..3 {
        let value = (source[channel] as f32 * alpha + target[channel] as f32 * below * (1.0 - alpha)) / out;
        target[channel] = value.round() as u8;
    }
    target[3] = (out * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Grid {
        Grid {
            x: vec![0.0, 1.0, 2.0].into(),
            y: vec![0.0, 1.0].into(),
            z: vec![0.5, 1.5].into(),
        }
    }

    #[test]
    fn samples_respect_edges_and_gaps() {
        assert_eq!(sample(&ramp(), 0.5, 0.5), Some(0.5));
        assert_eq!(sample(&ramp(), 1.5, 0.25), Some(1.5));
        assert_eq!(sample(&ramp(), 1., 0.5), Some(1.5));
        let mut grid = ramp();
        grid.z = vec![0., f64::NAN].into();
        assert_eq!(value(&grid, 1, 0, 0., 0., true), None);
        assert_eq!(value(&grid, 0, 0, 0.99, 0., true), Some(0.));
        assert_eq!(sample(&ramp(), 3.0, 0.5), None);
    }

    #[test]
    fn contour_shades_left_to_right() {
        let shading = Shading {
            range: Range { min: 0.0, max: 2.0 },
            scale: ColorScale::Viridis,
            levels: 0,
        };
        let raster = contour(&ramp(), Range { min: 0.0, max: 2.0 }, Range::UNIT, shading, 4, 2);
        let first = &raster.rgba[0..4];
        let last = &raster.rgba[12..16];
        assert_eq!(first[3], 255);
        assert_ne!(first, last);
        // Every row of a grid that only varies along x looks the same.
        assert_eq!(&raster.rgba[0..16], &raster.rgba[16..32]);
    }

    #[test]
    fn dots_cover_their_centre_and_leave_the_rest() {
        let raster = dots(&[Dot { x: 2.5, y: 2.5, rgba: [255, 0, 0, 255] }], 1.0, 40, 40);
        let at = |x: usize, y: usize| &raster.rgba[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];
        assert_eq!(at(2, 2), [255, 0, 0, 255]);
        assert_eq!(at(30, 30), [0, 0, 0, 0]);
    }
}
