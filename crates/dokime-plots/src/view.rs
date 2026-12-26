// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! What part of the data a plot shows, how the viewer moves it, and the falling-behind state.
//!
//! A viewport is the viewer's: new data never moves a viewport the viewer has panned or zoomed.
//! Only a fitted or following viewport tracks the data, and a double click returns to that.

use crate::scene::Rect;
use std::time::{Duration, Instant};

/// A closed interval of data values.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

impl Range {
    pub const UNIT: Range = Range { min: 0.0, max: 1.0 };

    pub fn span(self) -> f64 {
        self.max - self.min
    }

    pub fn contains(self, value: f64) -> bool {
        (self.min..=self.max).contains(&value)
    }

    /// The smallest range holding every finite value, if there is one.
    pub fn of(values: impl IntoIterator<Item = f64>) -> Option<Range> {
        let mut range: Option<Range> = None;
        for value in values.into_iter().filter(|value| value.is_finite()) {
            range = Some(match range {
                Some(range) => Range {
                    min: range.min.min(value),
                    max: range.max.max(value),
                },
                None => Range { min: value, max: value },
            });
        }
        range
    }

    /// The union of two ranges.
    pub fn union(self, other: Range) -> Range {
        Range {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }

    /// The range widened so a flat or empty span still has height, plus `margin` of its span on each side.
    pub fn padded(self, margin: f64) -> Range {
        let span = self.span();
        if span <= 0.0 || !span.is_finite() {
            let half = if self.min == 0.0 { 1.0 } else { self.min.abs() * 0.05 };
            return Range {
                min: self.min - half,
                max: self.max + half,
            };
        }
        Range {
            min: self.min - span * margin,
            max: self.max + span * margin,
        }
    }

    /// The range moved by `delta`.
    pub fn shifted(self, delta: f64) -> Range {
        Range {
            min: self.min + delta,
            max: self.max + delta,
        }
    }

    /// The range scaled by `factor` around `anchor`; below one zooms in.
    pub fn zoomed(self, anchor: f64, factor: f64) -> Range {
        Range {
            min: anchor - (anchor - self.min) * factor,
            max: anchor + (self.max - anchor) * factor,
        }
    }

    /// Where `value` sits in the range, as a fraction.
    pub fn fraction(self, value: f64) -> f64 {
        (value - self.min) / self.span()
    }

    /// The value at `fraction` of the range.
    pub fn at(self, fraction: f64) -> f64 {
        self.min + self.span() * fraction
    }
}

impl Rect {
    pub fn cursor_x(self, x: Range, point: [f32; 2]) -> Option<f64> {
        self.contains(point).then(|| x.at(((point[0] - self.x) / self.w).into()))
    }

    /// A one-axis drag fills the other axis. Short drags choose their longer direction.
    pub fn selection(self, start: [f32; 2], end: [f32; 2]) -> Option<Rect> {
        let [x, y] = start;
        let u = end[0].clamp(self.x, self.right());
        let v = end[1].clamp(self.y, self.bottom());
        let dx = (x - u).abs();
        let dy = (y - v).abs();
        if dx.max(dy) < 4. {
            return None;
        }
        let mut rect = self;
        if dx >= 24. || dx >= dy {
            rect.x = x.min(u);
            rect.w = dx;
        }
        if dy >= 24. || dy > dx {
            rect.y = y.min(v);
            rect.h = dy;
        }
        Some(rect)
    }

    pub fn apply_selection(self, rect: Rect, view: &mut Viewport) {
        let part = |start: f32, size: f32, full: f32| {
            if start <= 0.5 && size >= full - 0.5 {
                Range::UNIT
            } else {
                Range {
                    min: (start / full) as f64,
                    max: ((start + size) / full) as f64,
                }
            }
        };
        view.select(part(rect.x - self.x, rect.w, self.w), part(self.bottom() - rect.bottom(), rect.h, self.h));
    }

    pub fn pan(self, from: [f32; 2], to: [f32; 2], time_series: bool, view: &mut Viewport) {
        let dx = (to[0] - from[0]) / self.w;
        let dy = if time_series { 0. } else { (to[1] - from[1]) / self.h };
        view.pan(dx.into(), dy.into());
    }

    pub fn zoom(self, point: [f32; 2], factor: f64, view: &mut Viewport) {
        view.zoom(((point[0] - self.x) / self.w).into(), ((self.bottom() - point[1]) / self.h).into(), factor, factor);
    }
}

/// How the viewport chooses what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Every axis fits the data.
    Fit,
    /// The x axis shows the latest `span` of the data; y fits what is visible. For live time series.
    Follow {
        span: f64,
    },
    /// The x axis shows the last `span` of the data, or all of it when shorter; y fits what is
    /// visible. For data that has ended.
    Last {
        span: f64,
    },
    /// The viewer moved the view; data changes leave it alone.
    Held,
    HeldX,
    HeldY,
}

/// The ranges a plot shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Trace keys are zero-based positions in the model.
    pub hidden: Hidden,
    pub mode: Mode,
    /// The mode a reset returns to.
    pub home: Mode,
    pub x: Range,
    pub y: Range,
    /// The right y axis of a time series.
    pub right: Range,
    /// The part of the x axis a fitted live view shows, in place of all of the data.
    pub live: Option<Range>,
    /// The part and the hidden traces with which a live view stands still. While they stay the same
    /// y does too, and otherwise it fits only what is visible, not samples that have come since.
    pub still: Option<(Option<Range>, Hidden)>,
    /// Whether the plot draws its own legend. A host that shows the readout beside the plot
    /// (a statistics table with swatches) turns it off.
    pub legend: bool,
}

/// The data's extent along each axis, which a fitted or following viewport tracks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Extent {
    pub x: Option<Range>,
    pub y: Option<Range>,
    pub right: Option<Range>,
}

impl Viewport {
    pub fn new(home: Mode) -> Viewport {
        Viewport {
            hidden: Hidden::default(),
            mode: home,
            home,
            x: Range::UNIT,
            y: Range::UNIT,
            right: Range::UNIT,
            live: None,
            still: None,
            legend: true,
        }
    }

    /// The x range the next scene shows, as far as that does not depend on its data.
    pub fn next_x(&self) -> Range {
        self.live.filter(|_| self.tracking() == Mode::Fit).unwrap_or(self.x)
    }

    /// Tracks the data's x extent unless the viewer holds the view.
    pub fn track_x(&mut self, extent: Option<Range>) {
        self.x = self.next_x();
        let Some(extent) = extent else { return };
        match self.tracking() {
            Mode::Fit if self.live.is_some() => {}
            Mode::Fit => self.x = extent.padded(0.0),
            Mode::Last { span } => {
                let min = (extent.max - span).max(extent.min);
                self.x = Range { min, ..extent }.padded(0.0)
            }
            Mode::Follow { span } => self.x = Range { min: extent.max - span, max: extent.max },
            Mode::Held | Mode::HeldX | Mode::HeldY => {}
        }
    }

    /// What the x axis does while only y may be held.
    fn tracking(&self) -> Mode {
        if self.mode == Mode::HeldY { self.home } else { self.mode }
    }

    /// The x range the y axes fit: what is visible, and in a live view also the samples about to
    /// slide in, so the scale moves with the data's pages rather than with every frame.
    pub fn fitted_x(&self) -> Range {
        if self.live.is_some() && self.still.is_none() && self.tracking() == Mode::Fit {
            Range {
                min: f64::NEG_INFINITY,
                max: f64::INFINITY,
            }
        } else {
            self.x
        }
    }

    /// The part of the x axis the view is confined to; `None` when it shows all of the data.
    pub fn span_x(&self) -> Option<f64> {
        match self.tracking() {
            Mode::Fit | Mode::HeldY => None,
            Mode::Follow { span } | Mode::Last { span } => Some(span),
            Mode::Held | Mode::HeldX => Some(self.x.span()),
        }
    }

    /// Fits both axes to the data's extent, except x where [`Self::track_x`] confines it, unless
    /// the viewer holds the view.
    pub fn fit(&mut self, x: Option<Range>, y: Option<Range>) {
        if self.span_x().is_none()
            && let Some(x) = x
        {
            self.x = x;
        }
        if !self.holds_y()
            && let Some(y) = y
        {
            self.y = y;
        }
    }

    /// Fits y and the right axis to what the x range shows unless the viewer holds the view.
    /// A following view settles instead: it grows at once but shrinks only once the data has
    /// clearly left room, so the scale does not jump on every revision.
    pub fn track_y(&mut self, visible: Extent) {
        let fit = |current: Range, visible: Option<Range>, follow: bool| match visible.map(|range| range.padded(0.05)) {
            Some(wanted) if follow => settle(current, wanted),
            Some(wanted) => wanted,
            None => current,
        };
        if self.holds_y() || self.still == Some((self.live, self.hidden)) {
            return;
        }
        let follow = matches!(self.mode, Mode::Follow { .. });
        self.y = fit(self.y, visible.y, follow);
        self.right = fit(self.right, visible.right, follow);
    }

    pub fn holds_x(&self) -> bool {
        matches!(self.mode, Mode::Held | Mode::HeldX)
    }
    pub(crate) fn holds_y(&self) -> bool {
        matches!(self.mode, Mode::Held | Mode::HeldY)
    }

    fn hold(&mut self, x: bool, y: bool) {
        self.mode = match (x, y) {
            (true, true) => Mode::Held,
            (true, false) => Mode::HeldX,
            (false, true) => Mode::HeldY,
            (false, false) => self.home,
        };
    }

    /// Selects fractions of each axis, releasing axes spanned in full.
    pub fn select(&mut self, x: Range, y: Range) {
        let part = |r: Range, f: Range| Range { min: r.at(f.min), max: r.at(f.max) };
        self.hold(x != Range::UNIT, y != Range::UNIT);
        self.x = part(self.x, x);
        self.y = part(self.y, y);
        self.right = part(self.right, y);
    }

    /// Moves the view with a drag of `dx` and `dy` fractions of its size, rightwards and downwards.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.hold(self.holds_x() || dx != 0., self.holds_y() || dy != 0.);
        self.x = self.x.shifted(-dx * self.x.span());
        self.y = self.y.shifted(dy * self.y.span());
        self.right = self.right.shifted(dy * self.right.span());
    }

    /// Zooms around the point at fractions `(fx, fy)` of the view, by `factor` on each axis it names.
    pub fn zoom(&mut self, fx: f64, fy: f64, factor_x: f64, factor_y: f64) {
        self.hold(self.holds_x() || factor_x != 1., self.holds_y() || factor_y != 1.);
        self.x = self.x.zoomed(self.x.at(fx), factor_x);
        self.y = self.y.zoomed(self.y.at(fy), factor_y);
        self.right = self.right.zoomed(self.right.at(fy), factor_y);
    }

    /// Returns to fitting or following the data.
    pub fn reset(&mut self) {
        self.mode = self.home;
    }
}

/// The fraction of a following axis the data must stop using before the axis shrinks to it.
const SHRINK_BELOW: f64 = 0.6;

/// A following axis's next range: it grows to hold `wanted` and shrinks to it only once `wanted`
/// spans little of the axis or has moved off it.
fn settle(current: Range, wanted: Range) -> Range {
    let overlaps = wanted.min < current.max && wanted.max > current.min;
    if !overlaps || wanted.span() < current.span() * SHRINK_BELOW {
        return wanted;
    }
    current.union(wanted)
}

/// Shows how far a live plot trails its sources without flicker: it appears once the lag
/// passes a threshold, shows whole seconds, and clears only after the plot has kept up for a while.
#[derive(Clone, Debug)]
pub struct Lag {
    /// The lag at which the notice appears.
    pub threshold: Duration,
    /// How long the plot must keep up before the notice clears.
    pub settle: Duration,
    shown: Option<u64>,
    caught_up_since: Option<Instant>,
}

impl Default for Lag {
    fn default() -> Lag {
        Lag {
            threshold: Duration::from_secs(1),
            settle: Duration::from_secs(3),
            shown: None,
            caught_up_since: None,
        }
    }
}

impl Lag {
    /// Takes the latest report, `None` while the plot keeps up, and returns the whole seconds to show.
    pub fn observe(&mut self, behind: Option<Duration>, now: Instant) -> Option<u64> {
        match behind {
            Some(behind) if behind >= self.threshold => {
                self.caught_up_since = None;
                self.shown = Some(behind.as_secs());
            }
            _ if self.shown.is_some() => {
                let since = *self.caught_up_since.get_or_insert(now);
                if now.duration_since(since) >= self.settle {
                    self.shown = None;
                    self.caught_up_since = None;
                }
            }
            _ => {}
        }
        self.shown
    }

    pub fn shown(&self) -> Option<u64> {
        self.shown
    }
}

/// Visibility bits for up to 2048 trace positions, keeping the viewport copyable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hidden([u64; 32]);

impl Hidden {
    pub fn contains(&self, key: usize) -> bool {
        self.0.get(key / 64).is_some_and(|bits| bits & (1 << (key % 64)) != 0)
    }
    pub fn only(key: usize) -> Self {
        let mut hidden = Self([u64::MAX; 32]);
        hidden.toggle(key);
        hidden
    }
    pub fn toggle(&mut self, key: usize) {
        if let Some(bits) = self.0.get_mut(key / 64) {
            *bits ^= 1 << (key % 64);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn gestures_use_plot_pixels_and_release_unselected_axes() {
        let area = Rect { x: 10., y: 20., w: 200., h: 100. };
        let start = [110., 70.];
        assert!(area.selection(start, [113., 67.]).is_none());
        let mut view = Viewport::new(Mode::Fit);
        for (end, mode) in [([114., 70.], Mode::HeldX), ([133., 110.], Mode::HeldY), ([86., 46.], Mode::Held), ([400., 93.], Mode::HeldX)] {
            area.apply_selection(area.selection(start, end).unwrap(), &mut view);
            assert_eq!(view.mode, mode);
        }
        let mut view = Viewport::new(Mode::Fit);
        area.apply_selection(area.selection(start, [0., 0.]).unwrap(), &mut view);
        assert_eq!(view.x, Range { min: 0., max: 0.5 });
        assert_eq!(view.y, Range { min: 0.5, max: 1. });
        area.pan(start, [210., 120.], true, &mut view);
        assert_eq!((view.x.min, view.y.min), (-0.25, 0.5));
        area.pan(start, [10., 120.], false, &mut view);
        assert_eq!((view.x.min, view.y.min), (0., 0.75));
    }

    use super::*;

    #[test]
    fn data_never_moves_a_held_view() {
        let mut viewport = Viewport::new(Mode::Follow { span: 10.0 });
        viewport.track_x(Some(Range { min: 0.0, max: 100.0 }));
        assert_eq!(viewport.x, Range { min: 90.0, max: 100.0 });

        viewport.pan(0.5, 0.25);
        let held = viewport;
        viewport.track_x(Some(Range { min: 0.0, max: 200.0 }));
        viewport.track_y(Extent {
            y: Some(Range { min: -5.0, max: 5.0 }),
            ..Extent::default()
        });
        assert_eq!(viewport, held);

        viewport.reset();
        viewport.track_x(Some(Range { min: 0.0, max: 200.0 }));
        assert_eq!(viewport.x, Range { min: 190.0, max: 200.0 });
    }

    #[test]
    fn a_last_window_ends_with_the_data_and_never_outgrows_it() {
        let data = Range { min: 0.0, max: 100.0 };
        let mut viewport = Viewport::new(Mode::Last { span: 10.0 });
        viewport.track_x(Some(data));
        viewport.fit(Some(data), None);
        assert_eq!((viewport.x, viewport.span_x()), (Range { min: 90.0, max: 100.0 }, Some(10.0)));
        // y fits exactly what is visible, however wide it was before.
        for (min, max) in [(0.0, 10.0), (1.0, 9.0)] {
            let y = Some(Range { min, max });
            viewport.track_y(Extent { y, ..Extent::default() });
            assert_eq!(Some(viewport.y), y.map(|y| y.padded(0.05)));
        }
        viewport.zoom(0.5, 0.5, 0.5, 1.0);
        assert_eq!(viewport.span_x(), Some(5.0));
        viewport.reset();
        viewport.track_x(Some(data));
        assert_eq!(viewport.x.min, 90.0);
        viewport.mode = Mode::Last { span: 3600.0 };
        viewport.track_x(Some(data));
        assert_eq!(viewport.x, data);
    }

    #[test]
    fn following_axes_grow_at_once_and_shrink_only_when_settled() {
        let mut viewport = Viewport::new(Mode::Follow { span: 10.0 });
        let visible = |min: f64, max: f64| Extent {
            y: Some(Range { min, max }),
            ..Extent::default()
        };
        viewport.track_y(visible(0.0, 10.0));
        let first = viewport.y;
        assert_eq!(first, Range { min: -0.5, max: 10.5 });
        // A little less range keeps the axis still; a little more grows it.
        viewport.track_y(visible(1.0, 9.0));
        assert_eq!(viewport.y, first);
        let close = |range: Range, min: f64, max: f64| (range.min - min).abs() < 1e-9 && (range.max - max).abs() < 1e-9;
        viewport.track_y(visible(0.0, 12.0));
        assert!(close(viewport.y, -0.6, 12.6), "{:?}", viewport.y);
        // Data that settles into a small part of the axis takes it back.
        viewport.track_y(visible(4.0, 6.0));
        assert!(close(viewport.y, 3.9, 6.1), "{:?}", viewport.y);
    }

    #[test]
    fn zoom_keeps_the_anchor_in_place() {
        let mut viewport = Viewport::new(Mode::Fit);
        viewport.x = Range { min: 0.0, max: 10.0 };
        viewport.zoom(0.2, 0.5, 0.5, 1.0);
        assert_eq!(viewport.x, Range { min: 1.0, max: 6.0 });
        assert_eq!(viewport.mode, Mode::HeldX);
    }

    #[test]
    fn selecting_one_axis_releases_the_other() {
        let mut v = Viewport::new(Mode::Follow { span: 10. });
        let middle = Range { min: 0.25, max: 0.75 };
        v.select(middle, Range::UNIT);
        v.pan(0.5, 0.);
        v.track_y(Extent {
            y: Some(Range { min: 10., max: 20. }),
            ..Default::default()
        });
        assert_eq!(v.x, Range { min: 0., max: 0.5 });
        assert_eq!(v.y.min, 9.5);
        v.select(Range::UNIT, middle);
        v.track_x(Some(Range { min: 0., max: 40. }));
        assert_eq!(v.x.min, 30.);
        assert_eq!(v.right, middle);
    }

    #[test]
    fn a_live_view_moves_on_without_data_unless_held() {
        let mut v = Viewport::new(Mode::Fit);
        let live = |min| Some(Range { min, max: min + 10. });
        v.live = live(5.);
        v.track_x(None);
        assert_eq!(Some(v.x), live(5.));
        (v.mode, v.live) = (Mode::HeldX, live(6.));
        assert_eq!(Some(v.next_x()), live(5.));
    }

    #[test]
    fn lag_notice_holds_steady() {
        let start = Instant::now();
        let at = |seconds: f64| start + Duration::from_secs_f64(seconds);
        let mut lag = Lag::default();
        assert_eq!(lag.observe(Some(Duration::from_millis(400)), at(0.0)), None);
        assert_eq!(lag.observe(Some(Duration::from_millis(2600)), at(0.1)), Some(2));
        // A brief catch-up does not clear the notice.
        assert_eq!(lag.observe(None, at(0.2)), Some(2));
        assert_eq!(lag.observe(Some(Duration::from_millis(500)), at(2.0)), Some(2));
        assert_eq!(lag.observe(Some(Duration::from_secs(4)), at(2.1)), Some(4));
        assert_eq!(lag.observe(None, at(2.2)), Some(4));
        assert_eq!(lag.observe(None, at(5.3)), None);
    }
}
