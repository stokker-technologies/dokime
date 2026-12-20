// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Thins the points a viewport shows down to what its pixels can draw.
//!
//! The host already sends LTTB or summary windows; this only keeps a frame drawable while the
//! viewer pans or zooms between fetches, and it never changes the shape a pixel column shows.

use rayon::prelude::*;

use crate::view::Range;

/// Points above which a trace is reduced on several cores.
const PARALLEL_POINTS: usize = 1 << 17;

/// What one trace looks like across a strip of pixel columns.
#[derive(Clone, Debug, PartialEq)]
pub enum Reduced {
    /// Few enough points to draw each: `(x, y)` in data units, with `NaN` y marking a gap.
    Points(Vec<[f64; 2]>),
    /// More points than columns: the lowest and highest y in each occupied column, as
    /// `(column x, low, high)`, with `NaN` low and high marking a gap.
    Envelope(Vec<[f64; 3]>),
}

impl Reduced {
    /// The smallest range holding every y the reduction keeps.
    pub fn y_range(&self) -> Option<Range> {
        match self {
            Reduced::Points(points) => Range::of(points.iter().map(|point| point[1])),
            Reduced::Envelope(columns) => Range::of(columns.iter().flat_map(|column| [column[1], column[2]])),
        }
    }
}

/// The index range of ascending `x` that `visible` shows, widened by one point on each side so
/// lines run to the plot's edges.
pub fn visible_indices(x: &[f64], visible: Range) -> std::ops::Range<usize> {
    let start = x.partition_point(|value| *value < visible.min).saturating_sub(1);
    let end = (x.partition_point(|value| *value <= visible.max) + 1).min(x.len());
    start..end.max(start)
}

/// Reduces the ascending series `(x, y)` within `visible` to at most a few points per column.
pub fn reduce(x: &[f64], y: &[f64], visible: Range, columns: usize) -> Reduced {
    reduce_columns(x, y, visible, columns, 1.)
}

pub(crate) fn reduce_columns(x: &[f64], y: &[f64], visible: Range, columns: usize, stroke: f64) -> Reduced {
    let x = &x[..x.len().min(y.len())];
    let skip = x.partition_point(|v| !v.is_finite());
    let (x, y) = (&x[skip..], &y[skip..]);
    let indices = visible_indices(x, visible);
    let count = indices.len();
    let columns = columns.max(1);
    if count <= columns * 2 {
        let mut points = Vec::with_capacity(count);
        for index in indices {
            points.push([x[index], y[index]]);
        }
        return Reduced::Points(points);
    }
    let width = visible.span() / columns as f64;
    // A stroke wider than a device pixel also reaches in from neighbouring columns.
    let extra = (stroke - 1.).max(0.) * width * 0.5;
    let edge = |i: i64| visible.min + i as f64 * width;
    let envelope = |(column, range): (i64, std::ops::Range<usize>)| -> [[f64; 3]; 2] {
        let center = visible.min + (column as f64 + 0.5) * width;
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut gap = false;
        // A segment can cross the entire column without a sample inside it.
        if stroke > 0. {
            for (i, at) in [(range.start, edge(column) - extra), (range.end, edge(column + 1) + extra)] {
                if i == 0 || i == x.len() || !y[i - 1].is_finite() || !y[i].is_finite() {
                    continue;
                }
                if x[i - 1] < at && at <= x[i] {
                    let t = (at - x[i - 1]) / (x[i] - x[i - 1]);
                    let v = y[i - 1] * (1. - t) + y[i] * t;
                    low = low.min(v);
                    high = high.max(v);
                }
            }
        }
        for value in &y[range] {
            if value.is_nan() {
                gap = true;
            } else {
                low = low.min(*value);
                high = high.max(*value);
            }
        }
        let column = if low <= high { [center, low, high] } else { [center, f64::NAN, f64::NAN] };
        // A gap inside a column breaks the envelope after it.
        let marker = if gap && low <= high { [center, f64::NAN, f64::NAN] } else { [f64::NAN; 3] };
        [column, marker]
    };
    let advance = |mut i: usize, at: f64| {
        if count >= PARALLEL_POINTS {
            return i + x[i..indices.end].partition_point(|v| *v < at);
        }
        while i < indices.end && x[i] < at {
            i += 1;
        }
        i
    };
    let mut start = indices.start;
    let mut end = start;
    let ranges = (0..columns as i64).filter_map(|column| {
        start = advance(start, edge(column) - extra);
        end = advance(end, edge(column + 1) + extra);
        if column + 1 == columns as i64 {
            while end < indices.end && x[end] <= visible.max {
                end += 1;
            }
        }
        (start < end || stroke > 0. && start > 0 && end < x.len()).then_some((column, start..end))
    });
    let mut columns = Vec::with_capacity(columns + 2);
    let mut add = |[column, gap]: [[f64; 3]; 2]| {
        columns.push(column);
        if !gap[0].is_nan() {
            columns.push(gap);
        }
    };
    if count >= PARALLEL_POINTS {
        ranges.collect::<Vec<_>>().into_par_iter().map(envelope).collect::<Vec<_>>().into_iter().for_each(add);
    } else {
        ranges.map(envelope).for_each(&mut add);
    }
    Reduced::Envelope(columns)
}

/// Thins an unordered path to the vertices at least `spacing` apart on screen; `to_screen` maps data to pixels.
pub fn thin_path(x: &[f64], y: &[f64], spacing: f32, to_screen: impl Fn(f64, f64) -> [f32; 2]) -> Vec<([f32; 2], usize)> {
    let mut kept: Vec<([f32; 2], usize)> = Vec::new();
    let mut last: Option<[f32; 2]> = None;
    let limit = spacing * spacing;
    for (index, (x, y)) in x.iter().zip(y).enumerate() {
        if !(x.is_finite() && y.is_finite()) {
            if last.take().is_some() {
                kept.push(([f32::NAN; 2], index));
            }
            continue;
        }
        let point = to_screen(*x, *y);
        let far = last.is_none_or(|last| {
            let (dx, dy) = (point[0] - last[0], point[1] - last[1]);
            dx * dx + dy * dy >= limit
        });
        if far {
            kept.push((point, index));
            last = Some(point);
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_series_keeps_every_visible_point_and_one_beyond() {
        let x = [0.0, 1.0, 2.0, 3.0, 4.0];
        let y = [0.0, 1.0, 0.0, 1.0, 0.0];
        let reduced = reduce(&x, &y, Range { min: 1.5, max: 2.5 }, 100);
        assert_eq!(reduced, Reduced::Points(vec![[1.0, 1.0], [2.0, 0.0], [3.0, 1.0]]));
    }

    #[test]
    fn dense_series_keeps_each_columns_extremes() {
        let x: Vec<f64> = (0..10_000).map(|index| index as f64 / 10_000.0).collect();
        let mut y: Vec<f64> = x.iter().map(|x| (x * 40.0).sin()).collect();
        y[5_000] = 9.0;
        let Reduced::Envelope(columns) = reduce(&x, &y, Range::UNIT, 100) else { panic!("expected an envelope") };
        assert_eq!(columns.len(), 100);
        assert_eq!(Reduced::Envelope(columns.clone()).y_range().map(|range| range.max), Some(9.0));
    }

    #[test]
    fn empty_columns_include_only_the_crossing_segment() {
        let x = [0., 0., 0., 0., 0., 0., 0., 0., 1.];
        let Reduced::Envelope(columns) = reduce(&x, &x, Range::UNIT, 4) else { panic!() };
        assert_eq!(columns, [[0.125, 0., 0.25], [0.375, 0.25, 0.5], [0.625, 0.5, 0.75], [0.875, 0.75, 1.]]);
    }

    #[test]
    fn gaps_break_the_envelope() {
        let x: Vec<f64> = (0..1_000).map(f64::from).collect();
        let y: Vec<f64> = (0..1_000).map(|index| if (400..600).contains(&index) { f64::NAN } else { 1.0 }).collect();
        let Reduced::Envelope(columns) = reduce(&x, &y, Range { min: 0.0, max: 1_000.0 }, 10) else { panic!() };
        assert!(columns.iter().any(|column| column[1].is_nan()));
    }

    #[test]
    fn parallel_and_serial_reductions_agree() {
        let x: Vec<f64> = (0..PARALLEL_POINTS * 2).map(|index| index as f64).collect();
        let y: Vec<f64> = x.iter().map(|x| (x * 0.001).sin()).collect();
        let visible = Range { min: 0.0, max: x.len() as f64 };
        let whole = reduce(&x, &y, visible, 500);
        let half = reduce(&x[..PARALLEL_POINTS - 1], &y[..PARALLEL_POINTS - 1], Range { min: 0.0, max: visible.max / 2.0 }, 250);
        let (Reduced::Envelope(whole), Reduced::Envelope(half)) = (whole, half) else { panic!() };
        assert_eq!(&whole[..200], &half[..200]);
    }
}
