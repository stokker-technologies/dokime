// SPDX-License-Identifier: Apache-2.0

//! The host's ordered trace tables. Each row supplies the units of its own
//! measurements. Only differences from the first row need space on the wire.

use crate::{HistogramRead, PathSummary, Result, Spectrum, TimeSummary, expressions, scalar};
use dokime_protocol::host::plots::{PlotBoxSummary, PlotColumn, PlotStatisticCell, PlotStatisticColumn, PlotStatisticRow, PlotStatistics};
use dokime_protocol::model::{Aggregate, Value, value::Kind};

fn row<const N: usize>(table: &mut PlotStatistics, fields: [(&str, &str, &str, Option<Value>); N]) {
    if table.columns.is_empty() {
        table.columns = fields
            .iter()
            .map(|&(id, name, unit, _)| PlotStatisticColumn {
                id: id.into(),
                name: name.into(),
                unit: unit.into(),
            })
            .collect();
    }
    let cells = fields
        .into_iter()
        .zip(&table.columns)
        .map(|((id, _, unit, value), column)| {
            debug_assert_eq!(id, column.id);
            PlotStatisticCell {
                value,
                unit: (unit != column.unit).then(|| unit.into()),
            }
        })
        .collect();
    table.rows.push(PlotStatisticRow { cells });
}

fn number(v: f64) -> Option<Value> {
    v.is_finite().then_some(Value { kind: Some(Kind::Number(v)) })
}

fn count(n: u64) -> Option<Value> {
    Some(Value { kind: Some(Kind::UnsignedInteger(n)) })
}

pub fn time(table: &mut PlotStatistics, u: &str, s: TimeSummary) {
    row(
        table,
        [
            ("count", "Count", "", count(s.count)),
            ("min", "Min", u, s.min),
            ("max", "Max", u, s.max),
            ("mean", "Mean", u, s.mean),
            ("median", "Median", u, s.median),
            ("std", "Standard Deviation", u, s.std.and_then(number)),
            ("rms", "RMS", u, s.rms.and_then(number)),
        ],
    );
}

pub fn histogram(table: &mut PlotStatistics, u: &str, h: &HistogramRead) {
    row(
        table,
        [
            ("count", "Count", "", count(h.series.count)),
            ("mean", "Mean", u, h.mean.clone()),
            ("std", "Standard Deviation", u, h.std.and_then(number)),
            ("mode", "Mode", u, h.mode.clone()),
        ],
    );
}

pub fn path(table: &mut PlotStatistics, x: &str, y: &str, p: &PathSummary) {
    let [dx, dy] = p.ranges();
    let measured = |v| if p.count > 0 { number(v) } else { None };
    row(
        table,
        [
            ("count", "Count", "", count(p.count)),
            ("x_range", "X Range", x, measured(dx)),
            ("y_range", "Y Range", y, measured(dy)),
            ("path_length", "Path Length", x, if x == y { measured(p.length) } else { None }),
        ],
    );
}

pub fn boxes(table: &mut PlotStatistics, u: &str, b: &PlotBoxSummary, outliers: Option<u64>) {
    let iqr = match (&b.q1, &b.q3) {
        (Some(Value { kind: Some(Kind::Number(q1)) }), Some(Value { kind: Some(Kind::Number(q3)) })) => number(q3 - q1),
        _ => None,
    };
    row(
        table,
        [
            ("count", "Count", "", count(b.count)),
            ("median", "Median", u, b.median.clone()),
            ("q1", "Q1", u, b.q1.clone()),
            ("q3", "Q3", u, b.q3.clone()),
            ("iqr", "IQR", u, iqr),
            ("outliers", "Outliers", "", outliers.and_then(count)),
        ],
    );
}

/// Count categories and sum their exact reduced totals, retaining the first maximum on ties.
pub fn bar(table: &mut PlotStatistics, u: &str, c: &PlotColumn) -> Result<()> {
    let mut sum = expressions::accumulator(Aggregate::Sum, 0.0)?;
    let mut max = None;
    let mut category = None;
    for (i, (key, total)) in c.x.iter().zip(&c.totals).enumerate() {
        let v = scalar::from_wire(total)?;
        sum.push(i as u64, &v)?;
        if max.as_ref().map(|m| v.compare(m)).transpose().map_err(|e| crate::Error::Invalid(e.to_string()))?.is_none_or(|o| o.is_gt()) {
            max = Some(v);
            category = Some(Value {
                kind: Some(Kind::Text(scalar::text(&scalar::from_wire(key)?))),
            });
        }
    }
    let total = if max.is_some() { Some(scalar::wire(&sum.finish(&mut || Ok(()))?)?) } else { None };
    row(
        table,
        [
            ("count", "Count", "", count(c.totals.len() as u64)),
            ("total", "Total", u, total),
            ("max", "Maximum", u, max.as_ref().map(scalar::wire).transpose()?),
            ("category", "Category", "", category),
        ],
    );
    Ok(())
}

pub fn cells(table: &mut PlotStatistics, u: &str, values: impl Iterator<Item = f64>) {
    let (mut min, mut max, mut mean, mut n) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0);
    for v in values.filter(|v| v.is_finite()) {
        n += 1;
        min = min.min(v);
        max = max.max(v);
        mean += (v - mean) / n as f64;
    }
    row(
        table,
        [
            ("min", "Minimum", u, number(min)),
            ("max", "Maximum", u, number(max)),
            ("mean", "Mean", u, if n == 0 { None } else { number(mean) }),
            ("cell_count", "Cell Count", "", count(n)),
        ],
    );
}

pub fn spectrum(table: &mut PlotStatistics, u: &str, s: Spectrum) {
    let [h2, h3, h4, h5] = s.harmonics;
    row(
        table,
        [
            ("fundamental_frequency", "Fundamental Frequency", "Hz", s.frequency.and_then(number)),
            ("fundamental_magnitude", "Fundamental Magnitude", u, s.magnitude.and_then(number)),
            ("thd", "THD", "%", s.thd.and_then(number)),
            ("h2", "Harmonic 2", "%", h2.and_then(number)),
            ("h3", "Harmonic 3", "%", h3.and_then(number)),
            ("h4", "Harmonic 4", "%", h4.and_then(number)),
            ("h5", "Harmonic 5", "%", h5.and_then(number)),
            ("spur_frequency", "Largest Spur Frequency", "Hz", s.spur.and_then(number)),
            ("sfdr", "SFDR", "dB", s.sfdr.and_then(number)),
            ("total_rms", "Total RMS", u, s.rms.and_then(number)),
            ("dc", "DC", u, s.dc.and_then(number)),
        ],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_windows_preserve_alignment_and_only_counts_are_defined() {
        let mut table = PlotStatistics::default();
        path(&mut table, "m", "m", &PathSummary::default());
        assert_eq!(table.rows[0].cells[0].value, count(0));
        assert!(table.rows[0].cells[1..].iter().all(|c| c.value.is_none()));
        let mut table = PlotStatistics::default();
        cells(&mut table, "V", [f64::NAN].into_iter());
        assert!(table.rows[0].cells[..3].iter().all(|c| c.value.is_none()));
        assert_eq!(table.rows[0].cells[3].value, count(0));
    }

    #[test]
    fn bar_text_and_exact_values_survive_rounding_of_drawing_coordinates() {
        let mut t = PlotStatistics::default();
        let larger = 1_u64 << 60;
        let c = PlotColumn {
            x: ["A", "B"].map(|label| Value { kind: Some(Kind::Text(label.into())) }).into(),
            totals: [larger, larger + 1].map(|n| count(n).unwrap()).into(),
            ..Default::default()
        };
        bar(&mut t, "W", &c).unwrap();
        let cells = &t.rows[0].cells;
        assert_eq!(cells[1].value, count(larger * 2 + 1));
        assert_eq!(cells[2].value, count(larger + 1));
        assert_eq!(cells[3].value.as_ref().unwrap().kind, Some(Kind::Text("B".into())));
    }
}
