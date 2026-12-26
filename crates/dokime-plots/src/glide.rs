// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! How a live plot's time axis moves between the pages of samples it receives.
//!
//! Pages arrive unevenly, so a view that ended at the newest sample would stop and jump. A glide
//! ends a little behind it instead and moves at the pace samples arrive. It learns that pace from
//! the pages alone, never from the wall clock, so remote hosts and elapsed axes glide the same.
//! Times are seconds: `now` on any monotonic clock, the rest on the plot's axis.

use crate::model::{Band, Column, TimeSeries, Trace};
use crate::view::Range;

/// How far the view ends behind the newest sample; a wait for samples up to this long never shows.
pub const DELAY: f64 = 1.0;
/// The least time between two moves of the view, since each one redraws its window.
pub const PACE: f64 = 1.0 / 30.0;
/// How early a frame may take the next beat, as frames do not come at exact times.
const EARLY: f64 = 0.002;
/// The time constant with which the view closes a distance to where it should be.
const EASE: f64 = 0.25;
/// How much of each second a head start fades, so one early page does not set the pace for good.
const FADE: f64 = 0.01;

/// The beat all views on screen move on, so they share the redraws. It follows the frames rather
/// than a clock of its own: the same number of them passes between beats at any refresh rate.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pace {
    beat: Option<f64>,
}

impl Pace {
    /// Whether the frame at `now` falls on the beat. Asked once a frame.
    pub fn beat(&mut self, now: f64) -> bool {
        let due = self.beat.is_none_or(|beat| now - beat >= PACE - EARLY);
        if due {
            self.beat = Some(now);
        }
        due
    }
}

/// A live view of the last `span` seconds, or of the whole run where that is infinite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    pub span: f64,
    data: Range,
    /// The axis time of the newest sample less the clock's, at the promptest page.
    lead: f64,
    arrived: f64,
    /// Where the view ends, and when it was moved there.
    edge: f64,
    moved: f64,
}

impl Glide {
    /// Starts at rest on the newest sample.
    pub fn new(span: f64, data: Range, now: f64) -> Glide {
        Glide {
            span,
            data,
            lead: data.max - now,
            arrived: now,
            edge: data.max,
            moved: now,
        }
    }

    /// Takes the extent of the samples held once a page arrived.
    pub fn arrive(&mut self, data: Range, now: f64) {
        // Other data: the view never moves back within its own. A whole run's lone sample has no length
        // to move on from.
        if data.max < self.edge || (self.whole() && self.edge <= self.data.min) {
            *self = Glide::new(self.span, data, now);
            return;
        }
        self.advance(now);
        if data.max > self.data.max {
            let lead = data.max - now;
            // Samples later than the delay mean they had stopped, so the pace starts over from here.
            self.lead = if lead < self.lead - DELAY { lead } else { lead.max(self.lead - FADE * (now - self.arrived)) };
            self.arrived = now;
        }
        self.data = data;
    }

    /// Moves the view on to `now`: never back, and never past the newest sample.
    pub fn advance(&mut self, now: f64) {
        let short = self.moved + self.lead - DELAY - self.edge;
        let left = short * (-(now - self.moved) / EASE).exp();
        self.edge = (now + self.lead - DELAY - left).min(self.data.max).max(self.edge);
        self.moved = now;
    }

    /// Whether it shows the run from its first sample on.
    pub fn whole(&self) -> bool {
        self.span.is_infinite()
    }

    /// What the view shows: its span, or less while the data is shorter.
    pub fn range(&self) -> Range {
        if self.whole() {
            return Range { min: self.data.min, max: self.edge }.padded(0.0);
        }
        let from = self.edge - self.span;
        // A lone sample has no length of its own to show.
        let min = if self.data.min < self.edge { from.max(self.data.min) } else { from };
        Range { min, max: self.edge }
    }

    /// Whether the view shows everything there is, so nothing moves until a page arrives.
    pub fn rests(&self) -> bool {
        self.edge >= self.data.max
    }

    /// Puts back what `older` holds of the view from before each trace's first sample in `page`: a
    /// page holds the span up to its newest sample, so a view that ends behind it starts before it.
    /// A view that stands still passes what it shows, since nothing after that is worth keeping.
    pub fn keep(&mut self, page: &mut TimeSeries, older: &TimeSeries, still: Option<Range>) {
        if self.whole() {
            // Its pages hold everything.
            return;
        }
        let shown = still.unwrap_or(Range {
            min: self.edge - self.span,
            max: f64::INFINITY,
        });
        // The host trims markers to the page's span too.
        if let Some(page_x) = page.extent_x() {
            let trimmed = older.axes.markers.iter().filter(|m| (shown.min..page_x.min.min(shown.max)).contains(&m.x));
            let trimmed: Vec<_> = trimmed.filter(|m| !page.axes.markers.contains(m)).cloned().collect();
            page.axes.markers.splice(0..0, trimmed);
            page.axes.markers.sort_by(|a, b| a.x.total_cmp(&b.x));
        }
        // Groups come and go with the span, which moves the traces; one is found again by its label
        // while that is the only one like it.
        let same = |old: &Trace, new: &Trace| old.label == new.label && old.axis == new.axis;
        let aligned = page.y.len() == older.y.len() && page.y.iter().zip(&older.y).all(|(new, old)| same(old, new));
        for index in 0..page.y.len() {
            let like = |traces: &[Trace]| traces.iter().filter(|trace| same(trace, &page.y[index])).count();
            let old = if aligned {
                Some(index)
            } else if like(&older.y) == 1 && like(&page.y) == 1 {
                older.y.iter().position(|old| same(old, &page.y[index]))
            } else {
                None
            };
            if let Some(old) = old {
                extend_back(&mut page.y[index], &older.y[old], shown);
            }
        }
        self.data = page.extent_x().unwrap_or(self.data);
    }
}

impl TimeSeries {
    /// Goes on counting time from where `older` did. A page may count from its own first sample,
    /// which would renumber the axis each time.
    pub fn count_on(&mut self, older: &TimeSeries) {
        if let (Some(page), Some(older)) = (&mut self.axes.time_origin, older.axes.time_origin)
            && older.zero < page.zero
        {
            *page = older;
        }
    }

    /// The extent of every trace's time.
    pub fn extent_x(&self) -> Option<Range> {
        let ends = self.y.iter().filter_map(|trace| {
            Some(Range {
                min: *trace.x.first()?,
                max: *trace.x.last()?,
            })
        });
        ends.filter(|range| range.min.is_finite() && range.max.is_finite()).reduce(Range::union)
    }
}

fn extend_back(new: &mut Trace, old: &Trace, kept: Range) {
    // One more sample on each side draws the line up to the edge.
    let from = old.x.partition_point(|x| *x < kept.min).saturating_sub(1);
    let to = new.x.first().map_or(old.x.len(), |first| old.x.partition_point(|x| x < first));
    let to = to.min(old.x.partition_point(|x| *x <= kept.max) + 1);
    if from >= to || new.band.is_some() != old.band.is_some() {
        return;
    }
    let join = |old: &Column, new: &Column| -> Column { old.get(from..to).unwrap_or_default().iter().chain(new.iter()).copied().collect() };
    new.x = join(&old.x, &new.x);
    new.y = join(&old.y, &new.y);
    if let (Some(new), Some(old)) = (&mut new.band, &old.band) {
        *new = Band {
            low: join(&old.low, &new.low),
            high: join(&old.high, &new.high),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: f64 = 1.0 / 60.0;

    fn data(max: f64) -> Range {
        Range { min: max - 60.0, max }
    }

    /// Runs frames over `pages` (when each arrives, and its newest sample) and returns each frame's
    /// time and edge.
    fn run(pages: &[(f64, f64)], until: f64) -> Vec<(f64, f64)> {
        let mut pages = pages.iter().copied().peekable();
        let (start, newest) = pages.next().unwrap();
        let mut glide = Glide::new(60.0, data(newest), start);
        let frames = ((until - start) / FRAME) as usize;
        (1..=frames)
            .map(|frame| {
                let now = start + frame as f64 * FRAME;
                while let Some((at, newest)) = pages.next_if(|(at, _)| *at <= now) {
                    glide.arrive(data(newest), at);
                }
                let before = glide.range().max;
                glide.advance(now);
                assert!(glide.range().max >= before && glide.range().max <= glide.data.max);
                (now, glide.range().max)
            })
            .collect()
    }

    #[test]
    fn beats_are_even_at_any_refresh_rate() {
        for (rate, every) in [(30.0, 1), (60.0, 2), (75.0, 3), (120.0, 4), (144.0, 5), (165.0, 6), (240.0, 8)] {
            let mut pace = Pace::default();
            let beats: Vec<usize> = (0..2000)
                .filter(|frame| {
                    // Frames come up to half a millisecond early or late.
                    pace.beat(*frame as f64 / rate + [0.0, 0.0005, -0.0005][frame % 3])
                })
                .collect();
            assert!(beats.windows(2).all(|pair| pair[1] - pair[0] == every), "{rate} Hz");
        }
    }

    #[test]
    fn uneven_pages_move_the_view_at_an_even_pace() {
        // The axis counts from its own origin: only page arrivals pace the view.
        let gaps = [0.5, 0.2, 0.3, 0.5, 0.1, 0.4, 0.7, 0.2, 0.6, 0.5];
        let mut pages = vec![(7.0, 1000.0)];
        for gap in gaps.iter().cycle().take(60) {
            let (at, _) = pages[pages.len() - 1];
            // Each page is up to 60 ms late.
            pages.push((at + gap, 1000.0 + at + gap - 7.0 - 0.06 * gap));
        }
        let frames = run(&pages, pages[pages.len() - 1].0);
        for pair in frames.windows(2).filter(|pair| pair[0].0 > 10.0) {
            let pace = (pair[1].1 - pair[0].1) / FRAME;
            assert!((0.85..1.15).contains(&pace), "{pace} at {}", pair[0].0);
        }
        let (now, edge) = frames[frames.len() - 1];
        assert!((1000.0 + now - 7.0 - edge - DELAY).abs() < 0.1);
    }

    #[test]
    fn stopped_samples_bring_the_view_to_rest_and_new_ones_pick_it_up() {
        let mut pages: Vec<_> = (0..20).map(|n| (f64::from(n) * 0.5, f64::from(n) * 0.5)).collect();
        // Paused at 9.5 s: a minute passes without samples, on the clock but not on the axis.
        pages.extend((1..20).map(|n| (69.5 + f64::from(n) * 0.5, 9.5 + f64::from(n) * 0.5)));
        let frames = run(&pages, 75.0);
        let edge = |at: f64| frames.iter().find(|(now, _)| *now >= at).unwrap().1;
        assert_eq!((edge(11.5), edge(69.0)), (9.5, 9.5));
        assert!((74.9 - 60.0 - DELAY - edge(74.9)).abs() < 0.1, "{}", edge(74.9));
    }

    #[test]
    fn a_slow_stream_slides_to_each_sample_and_rests_on_it() {
        let pages: Vec<_> = (0..6).map(|n| (f64::from(n) * 5.0, f64::from(n) * 5.0)).collect();
        let frames = run(&pages, 25.0);
        let edge = |at: f64| frames.iter().find(|(now, _)| *now >= at).unwrap().1;
        // Most of the way at once, there within the delay, then still until the next one.
        assert!(edge(20.5) > 18.5 && edge(20.5) < 20.0);
        assert_eq!((edge(21.5), edge(24.9)), (20.0, 20.0));
    }

    #[test]
    fn a_whole_run_grows_evenly_from_its_first_sample() {
        // On a clock since 1970, the first sample alone shows as a fitted view has it.
        let first = 1.8e9;
        let ending = |seconds: f64| Range { min: first, max: first + seconds };
        let mut glide = Glide::new(f64::INFINITY, ending(0.0), 0.0);
        assert_eq!((glide.range(), glide.rests()), (ending(0.0).padded(0.0), true));
        // The next ones show at once, as there is nothing to move on from.
        glide.arrive(ending(0.5), 0.5);
        assert_eq!((glide.range(), glide.rests()), (ending(0.5), true));
        let mut edge = 0.5;
        for frame in 31..=1800 {
            let now = f64::from(frame) * FRAME;
            if frame % 30 == 0 {
                glide.arrive(ending(now), now);
            }
            glide.advance(now);
            let range = glide.range();
            assert_eq!(range.min, first);
            let moved = range.max - first - edge;
            assert!((0.0..2.5 * FRAME).contains(&moved), "{moved} at {now}");
            assert!(now < 5.0 || (moved - FRAME).abs() < 0.1 * FRAME, "{moved} at {now}");
            edge = range.max - first;
        }
        assert!((30.0 - DELAY - edge).abs() < 0.1, "{edge}");
    }

    #[test]
    fn a_view_stays_full_ends_whole_and_starts_over_on_other_data() {
        let trace = |range: std::ops::Range<i32>| Trace {
            x: range.clone().map(f64::from).collect(),
            y: range.map(|x| f64::from(x) * 2.0).collect(),
            ..Trace::default()
        };
        let plot = |range| TimeSeries {
            y: vec![trace(range)],
            ..TimeSeries::default()
        };
        let time = |zero| Some(crate::model::TimeAxis { zero, epoch_offset: 0.0 });
        let mut glide = Glide::new(10.0, Range { min: 0.0, max: 10.0 }, 0.0);
        let mut older = plot(0..11);
        older.axes.time_origin = time(0.0);
        let mut page = plot(5..16);
        page.axes.time_origin = time(5.0);
        // They share a cursor, wherever their labels start.
        let clock = |plot: &TimeSeries| crate::model::Plot::TimeSeries(plot.clone()).clock();
        assert_eq!(clock(&page), clock(&older));
        page.count_on(&older);
        glide.arrive(page.extent_x().unwrap(), 5.5);
        glide.keep(&mut page, &older, None);
        // The view has come to 14.0 by now at most, so to 4.0 on the left.
        assert_eq!((page.y[0].x[0] <= glide.range().min, page.axes.time_origin), (true, time(0.0)));
        assert_eq!(glide.range().span(), 10.0);
        // The whole run starts before the window it replaces, and so does its axis.
        let mut whole = plot(0..16);
        whole.axes.time_origin = time(0.0);
        page.axes.time_origin = time(5.0);
        whole.count_on(&page);
        assert_eq!(whole.axes.time_origin, time(0.0));
        // A view that stands still keeps what it shows and no more, however long that lasts.
        let mut later = plot(50..61);
        glide.keep(&mut later, &plot(3..16), Some(Range { min: 3.5, max: 13.5 }));
        assert_eq!((later.y[0].x[0], later.y[0].x[11], later.y[0].x[12]), (3.0, 14.0, 50.0));
        // Traces keep their own samples as others come, and a marker the page no longer holds stays.
        let named = |label: &str, range| Trace { label: label.into(), ..trace(range) };
        let marker = |x| crate::model::Marker {
            x,
            label: String::new(),
            color: crate::color::Theme::light().trace(0),
        };
        let mut older = TimeSeries {
            y: vec![named("b", 0..11)],
            ..TimeSeries::default()
        };
        older.axes.markers = vec![marker(1.0), marker(4.5), marker(8.0)];
        let mut grouped = TimeSeries {
            y: vec![named("a", 5..16), named("b", 5..16)],
            ..TimeSeries::default()
        };
        grouped.axes.markers = vec![marker(8.0)];
        glide.keep(&mut grouped, &older, Some(Range { min: 3.5, max: 13.5 }));
        assert_eq!(grouped.y, [named("a", 5..16), named("b", 3..16)]);
        assert_eq!(grouped.axes.markers, [marker(4.5), marker(8.0)]);
        // Two of one label can not be told apart once they have moved.
        let pair = |range: std::ops::Range<i32>| vec![named("a", range.clone()), named("a", range)];
        let older = TimeSeries { y: pair(0..11), ..TimeSeries::default() };
        let mut moved = TimeSeries {
            y: [pair(5..16), vec![named("b", 5..16)]].concat(),
            ..TimeSeries::default()
        };
        glide.keep(&mut moved, &older, None);
        assert_eq!(moved.y[1], named("a", 5..16));

        let mut glide = Glide::new(10.0, Range { min: 3.0, max: 13.0 }, 0.0);
        glide.arrive(Range { min: 3.0, max: 17.0 }, 2.0);
        glide.advance(2.1);
        assert!(!glide.rests() && glide.range().max < 17.0 && (glide.range().span() - 10.0).abs() < 1e-9);
        glide.arrive(Range { min: 0.0, max: 2.0 }, 3.0);
        assert_eq!((glide.range(), glide.rests()), (Range { min: 0.0, max: 2.0 }, true));
        // The first sample of a run, on a clock since 1970: the edge holds as the next ones come.
        let first = Glide::new(10.0, Range { min: 1.8e9, max: 1.8e9 }, 0.0);
        assert_eq!(first.range(), Range { min: 1.8e9 - 10.0, max: 1.8e9 });
    }
}
