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
    (first..=last)
        .map(|index| {
            // Multiplying the index keeps ticks exact where repeated adds would drift.
            let value = index as f64 * step;
            Tick { value, label: label(value, step, kind) }
        })
        .collect()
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

pub fn number(value: f64) -> String {
    if value == 0. {
        return "0".into();
    }
    if !(1e-4..1e7).contains(&value.abs()) {
        return format!("{value:.4e}");
    }
    format!("{value:.6}").trim_end_matches('0').trim_end_matches('.').to_owned()
}

pub(crate) fn x_ticks(range: Range, target: usize, kind: AxisKind, origin: Option<TimeAxis>) -> Vec<Tick> {
    let Some(TimeAxis { zero: start, .. }) = origin else { return ticks(range, target, kind) };
    let mut result = ticks(range.shifted(-start), target, AxisKind::Elapsed);
    for t in &mut result {
        t.label = number(t.value);
        t.value += start;
    }
    result
}

pub(crate) fn cursor(value: f64, span: f64, kind: AxisKind, origin: Option<TimeAxis>) -> String {
    let Some(time) = origin else { return readout(value, span, kind) };
    let ms = (((value + time.epoch_offset) * 1000.).round() as i64).rem_euclid(86400000);
    format!("{:02}:{:02}:{:02}.{:03} UTC", ms / 3600000, ms / 60000 % 60, ms / 1000 % 60, ms % 1000)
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
        AxisKind::Log => log_label(value),
        AxisKind::Value | AxisKind::Count => value_label(value, step),
        AxisKind::Elapsed => elapsed_label(value, step),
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
        return format!("{value:.2e}");
    }
    format!("{value:.*}", decimals(step).min(8))
}

fn elapsed_label(seconds: f64, step: f64) -> String {
    let sign = if seconds < 0.0 { "-" } else { "" };
    let fraction_digits = decimals(step);
    // Rounding first keeps a readout like 2.999 from printing a carried fraction.
    let scale = 10f64.powi(fraction_digits as i32);
    let seconds = (seconds.abs() * scale).round() / scale;
    let whole = seconds.floor() as u64;
    let fraction = if fraction_digits > 0 {
        let text = format!("{:.*}", fraction_digits, seconds.fract());
        text.strip_prefix('0').unwrap_or(&text).to_owned()
    } else {
        String::new()
    };
    let (hours, minutes, secs) = (whole / 3600, (whole / 60) % 60, whole % 60);
    if hours > 0 {
        format!("{sign}{hours}:{minutes:02}:{secs:02}{fraction}")
    } else if minutes > 0 || step >= 60.0 {
        format!("{sign}{minutes}:{secs:02}{fraction}")
    } else {
        format!("{sign}{secs}{fraction} [s]")
    }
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
        assert_eq!(labels(0.0, 300.0, 5, AxisKind::Elapsed), ["0:00", "1:00", "2:00", "3:00", "4:00", "5:00"]);
        assert_eq!(labels(0.0, 4.0, 4, AxisKind::Elapsed), ["0 [s]", "1 [s]", "2 [s]", "3 [s]", "4 [s]"]);
        assert_eq!(labels(3600.0, 3660.0, 2, AxisKind::Elapsed), ["1:00:00", "1:00:30", "1:01:00"]);
        let start = 1800000000.;
        let ticks =
            x_ticks(Range { min: start + 20., max: start + 80. }, 3, AxisKind::Value, Some(TimeAxis { zero: start, epoch_offset: 0. }));
        assert_eq!(ticks.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["20", "40", "60", "80"]);
        assert_eq!(cursor(start, 60., AxisKind::Value, Some(TimeAxis { zero: start, epoch_offset: 0. })), "08:00:00.000 UTC");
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
