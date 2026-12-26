// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Tick positions and labels for value and elapsed-time axes.

use crate::model::{AxisKind, TimeAxis};
use crate::view::Range;

/// One labelled tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Tick {
    pub value: f64,
    pub label: String,
}

/// Ticks inside `range`, about `target` of them, labelled for `kind`.
pub fn ticks(range: Range, target: usize, kind: AxisKind) -> Vec<Tick> {
    let span = range.span();
    if !(span.is_finite() && span > 0.0) || target == 0 {
        return Vec::new();
    }
    if kind == AxisKind::Log {
        let mut ticks = ticks(range, target.min(span.ceil() as usize).max(1), AxisKind::Value);
        for t in &mut ticks {
            t.label = log_label(t.value);
        }
        distinct(&mut ticks, kind);
        return ticks;
    }
    let raw = span / target as f64;
    let step = match kind {
        AxisKind::Count => nice_step(raw).max(1.),
        AxisKind::Value | AxisKind::Log => nice_step(raw),
        AxisKind::Elapsed => elapsed_step(raw),
    };
    // The tolerance keeps ends like -0.3 / 0.1 = -2.999… on the grid.
    let first = (range.min / step - 1e-9).ceil() as i64;
    let last = (range.max / step + 1e-9).floor() as i64;
    let mut result: Vec<_> = (first..=last)
        .map(|index| {
            // Multiplying the index keeps ticks exact where repeated adds would drift.
            let value = index as f64 * step;
            Tick { value, label: label(value, step, kind) }
        })
        .collect();
    distinct(&mut result, kind);
    result
}

fn distinct(ticks: &mut Vec<Tick>, kind: AxisKind) {
    if ticks.windows(2).any(|pair| pair[0].label == pair[1].label) {
        for tick in ticks.iter_mut() {
            let value = if kind == AxisKind::Log { 10f64.powf(tick.value) } else { tick.value };
            tick.label = format!("{value:e}");
        }
        ticks.dedup_by(|a, b| a.label == b.label);
    }
}

/// A label for `value` with the precision a hover readout needs, given the visible `span`.
pub fn readout(value: f64, span: f64, kind: AxisKind) -> String {
    if kind == AxisKind::Value && span <= 0. {
        return number(value);
    }
    let step = match kind {
        AxisKind::Count => 1.,
        AxisKind::Value | AxisKind::Log => nice_step(span / 100.0),
        AxisKind::Elapsed => elapsed_step(span / 100.0).min(1.0),
    };
    label(value, step, kind)
}

/// A measured or computed value whose author set no precision: whole numbers whole, others with two
/// decimals. A value too small for those keeps two significant digits, unless it is no more than
/// what is left of rounding.
pub fn number(value: f64) -> String {
    let size = value.abs();
    if value == 0. {
        return "0".into();
    }
    if !value.is_finite() || value.fract() == 0. && size < 1e12 {
        return format!("{value}");
    }
    match size {
        1e7.. => format!("{value:.2e}"),
        0.005.. => format!("{value:.2}"),
        1e-4.. => format!("{value:.*}", (1. - size.log10().floor()) as usize),
        1e-12.. => format!("{value:.1e}"),
        _ => "0.00".into(),
    }
}

pub(crate) fn x_ticks(range: Range, target: usize, kind: AxisKind, origin: Option<TimeAxis>) -> Vec<Tick> {
    let Some(TimeAxis { zero: start, .. }) = origin else { return ticks(range, target, kind) };
    let mut result = ticks(range.shifted(-start), target, AxisKind::Elapsed);
    for t in &mut result {
        t.value += start;
    }
    result
}

pub(crate) fn cursor(
    value: f64, span: f64, kind: AxisKind, origin: Option<TimeAxis>, ticks: &[Tick], local_time: Option<fn(i64, bool) -> String>,
) -> String {
    if let (Some(time), Some(format)) = (origin, local_time) {
        return format(((value + time.epoch_offset) * 1000.).round() as i64, span > 86400.);
    }
    label(value, tick_step(span, ticks), kind)
}

/// A measured value under the cursor: a [`number`], with more digits once the axis is zoomed in
/// past what its two decimals tell apart.
pub(crate) fn reading(value: f64, span: f64, kind: AxisKind, ticks: &[Tick]) -> String {
    let step = tick_step(span, ticks);
    match kind {
        AxisKind::Log => number(10f64.powf(value)),
        _ if step >= 0.01 && value.abs() < 1e7 => number(value),
        _ => label(value, step, kind),
    }
}

fn tick_step(span: f64, ticks: &[Tick]) -> f64 {
    match ticks {
        [a, b, ..] => (b.value - a.value) * (1. + 1e-9),
        _ => span / 10.,
    }
}

fn log_label(exponent: f64) -> String {
    let value = 10f64.powf(exponent);
    if !(-4.0..6.0).contains(&exponent) {
        return format!("{value:.3e}");
    }
    format!("{value:.8}").trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn label(value: f64, step: f64, kind: AxisKind) -> String {
    match kind {
        AxisKind::Log => {
            let magnitude = 10f64.powf(value);
            let precision = decimals(magnitude * step.clamp(0.5, 1.) / 100.).min(8);
            if !(-4.0..6.0).contains(&value) {
                return format!("{magnitude:.2e}");
            }
            format!("{magnitude:.precision$}")
        }
        AxisKind::Value | AxisKind::Count | AxisKind::Elapsed => value_label(value, step),
    }
}

/// The 1, 2 or 5 times a power of ten closest above `raw`.
fn nice_step(raw: f64) -> f64 {
    let magnitude = 10f64.powf(raw.log10().floor());
    let fraction = raw / magnitude;
    let nice = if fraction <= 1.0 {
        1.0
    } else if fraction <= 2.0 {
        2.0
    } else if fraction <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * magnitude
}

/// Steps that land on clock boundaries: seconds, minutes, hours and days.
fn elapsed_step(raw: f64) -> f64 {
    const STEPS: [f64; 18] =
        [1.0, 2.0, 5.0, 10.0, 15.0, 20.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0, 43200.0];
    if raw < 1.0 {
        return nice_step(raw);
    }
    STEPS.iter().copied().find(|step| *step >= raw).unwrap_or_else(|| (raw / 86400.0).ceil() * 86400.0)
}

fn decimals(step: f64) -> usize {
    if step >= 1.0 { 0 } else { (-step.log10().floor()) as usize }
}

fn value_label(value: f64, step: f64) -> String {
    let value = if value.abs() < step * 1e-9 { 0.0 } else { value };
    let magnitude = value.abs().max(step);
    if !(1e-4..1e7).contains(&magnitude) {
        let digits = (magnitude.log10().floor() - step.log10().floor()).clamp(2., 16.) as usize;
        return format!("{value:.digits$e}");
    }
    format!("{value:.*}", decimals(step).min(8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(min: f64, max: f64, target: usize, kind: AxisKind) -> Vec<String> {
        ticks(Range { min, max }, target, kind).into_iter().map(|tick| tick.label).collect()
    }

    #[test]
    fn value_ticks_use_one_two_five_steps() {
        assert_eq!(labels(0.0, 10.0, 5, AxisKind::Value), ["0", "2", "4", "6", "8", "10"]);
        assert_eq!(labels(-0.3, 0.3, 6, AxisKind::Value), ["-0.3", "-0.2", "-0.1", "0.0", "0.1", "0.2", "0.3"]);
    }

    #[test]
    fn elapsed_ticks_land_on_clock_boundaries() {
        assert_eq!(labels(0.0, 300.0, 5, AxisKind::Elapsed), ["0", "60", "120", "180", "240", "300"]);
        assert_eq!(labels(0.0, 4.0, 4, AxisKind::Elapsed), ["0", "1", "2", "3", "4"]);
        assert_eq!(labels(3600.0, 3660.0, 2, AxisKind::Elapsed), ["3600", "3630", "3660"]);
        let start = 1800000000.;
        let ticks =
            x_ticks(Range { min: start + 20., max: start + 80. }, 3, AxisKind::Value, Some(TimeAxis { zero: start, epoch_offset: 0. }));
        assert_eq!(ticks.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["20", "40", "60", "80"]);
        let origin = Some(TimeAxis { zero: start, epoch_offset: 0. });
        let local = Some((|ms, date| format!("{ms} {date}")) as fn(i64, bool) -> String);
        assert_eq!(cursor(start, 86401., AxisKind::Value, origin, &ticks, local), "1800000000000 true");
        assert_eq!(cursor(32.845, 60., AxisKind::Value, None, &ticks, None), "33");
    }

    #[test]
    fn close_ticks_have_distinct_labels() {
        for kind in [AxisKind::Elapsed, AxisKind::Value, AxisKind::Log] {
            let ticks = if kind == AxisKind::Log { labels(7., 7.00001, 5, kind) } else { labels(-1.8e9, -1.8e9 + 4., 5, kind) };
            assert!(ticks.len() > 1 && ticks.windows(2).all(|pair| pair[0] != pair[1]));
        }
    }

    #[test]
    fn frequency_cursor_rounds_to_the_axis() {
        assert_eq!(cursor(249.84640236_f64.log10(), 3., AxisKind::Log, None, &[], None), "250");
        let ticks = ticks(Range { min: 249.5, max: 250.5 }, 10, AxisKind::Value);
        assert_eq!(cursor(249.84640236, 1., AxisKind::Value, None, &ticks, None), "249.8");
    }

    #[test]
    fn measured_values_show_two_decimals() {
        for (value, text) in [
            (230., "230"),
            (-325.2691, "-325.27"),
            (229.9999, "230.00"),
            (0.1, "0.10"),
            (0., "0"),
            (-0., "0"),
            (0.0012, "0.0012"),
            (-0.000123, "-0.00012"),
            (0.0000256, "2.6e-5"),
            (4.9e-13, "0.00"),
            (-4.9e-13, "0.00"),
            (868_100_000., "868100000"),
            (12_345_678.9, "1.23e7"),
        ] {
            assert_eq!(number(value), text);
        }
        assert_eq!(reading(325.2691, 800., AxisKind::Value, &[]), "325.27");
        assert_eq!(reading(249.84640236_f64.log10(), 3., AxisKind::Log, &[]), "249.85");
        assert_eq!(reading(1.23456, 0.01, AxisKind::Value, &[]), "1.235");
    }

    #[test]
    fn empty_ranges_have_no_ticks() {
        assert!(ticks(Range { min: 1.0, max: 1.0 }, 5, AxisKind::Value).is_empty());
        assert!(ticks(Range { min: 0.0, max: f64::NAN }, 5, AxisKind::Value).is_empty());
    }
}

#[test]
fn log_ticks_label_decades() {
    let labels: Vec<_> = ticks(Range { min: -1., max: 2. }, 3, AxisKind::Log).into_iter().map(|t| t.label).collect();
    assert_eq!(labels, ["0.1", "1", "10", "100"]);
}
