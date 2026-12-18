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

/// Shades `grid` over the `x` and `y` ranges a `width` by `height` image shows.
pub fn contour(grid: &Grid, x: Range, y: Range, shading: Shading, width: u32, height: u32) -> Raster {
    let Shading { range: z, scale, levels } = shading;
    let (columns, rows) = (grid.x.len(), grid.y.len());
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    if columns < 2 || rows < 2 || grid.z.len() < columns * rows || width == 0 || height == 0 {
        return Raster { width, height, rgba };
    }
    let table = scale.table(TABLE);
    // Each pixel column's grid cell and the fraction across it, found once for every row.
    let cells = |axis: &[f64], range: Range, count: u32, flip: bool| -> Vec<Option<(usize, f64)>> {
        (0..count)
            .map(|pixel| {
                let fraction = (pixel as f64 + 0.5) / count as f64;
                let value = range.at(if flip { 1.0 - fraction } else { fraction });
                let index = axis.partition_point(|edge| *edge <= value);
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
    let values = &grid.z;
    rgba.par_chunks_mut(width as usize * 4).zip(down.par_iter()).for_each(|(row, cell)| {
        let Some((j, fy)) = *cell else { return };
        let (top, bottom) = (&values[j * columns..(j + 1) * columns], &values[(j + 1) * columns..(j + 2) * columns]);
        for (pixel, cell) in row.as_chunks_mut::<4>().0.iter_mut().zip(&across) {
            let Some((i, fx)) = *cell else { continue };
            let lower = top[i] + (top[i + 1] - top[i]) * fx;
            let upper = bottom[i] + (bottom[i + 1] - bottom[i]) * fx;
            pixel.copy_from_slice(&shade(lower + (upper - lower) * fy));
        }
    });
    Raster { width, height, rgba }
}

/// The grid's value at `(x, y)` by bilinear interpolation, if the point lies on the grid.
pub fn sample(grid: &Grid, x: f64, y: f64) -> Option<f64> {
    let columns = grid.x.len();
    let locate = |axis: &[f64], value: f64| {
        let index = axis.partition_point(|edge| *edge <= value);
        (index > 0 && index < axis.len()).then(|| (index - 1, (value - axis[index - 1]) / (axis[index] - axis[index - 1])))
    };
    let (i, fx) = locate(&grid.x, x)?;
    let (j, fy) = locate(&grid.y, y)?;
    let at = |row: usize, column: usize| grid.z.get(row * columns + column).copied();
    let lower = at(j, i)? + (at(j, i + 1)? - at(j, i)?) * fx;
    let upper = at(j + 1, i)? + (at(j + 1, i + 1)? - at(j + 1, i)?) * fx;
    Some(lower + (upper - lower) * fy)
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
            z: vec![0.0, 1.0, 2.0, 0.0, 1.0, 2.0].into(),
        }
    }

    #[test]
    fn samples_interpolate_between_grid_points() {
        assert_eq!(sample(&ramp(), 0.5, 0.5), Some(0.5));
        assert_eq!(sample(&ramp(), 1.5, 0.25), Some(1.5));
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
