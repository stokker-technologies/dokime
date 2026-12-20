//! The legend table under a plot, shared by the app and the report: which columns a plot kind
//! shows and the unit beside every value.

use crate::Color;
use crate::model::{AxisKind, Plot, TraceAxis};
use crate::scene::Readout;

/// The whole-run statistics the host sends per trace, after the trace's name.
pub const STATISTICS: [&str; 7] = ["Count", "Min", "Max", "Mean", "Median", "Std Dev", "RMS"];

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Column titles after the trace column.
    pub columns: Vec<&'static str>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub color: Color,
    pub cells: Vec<Value>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Value {
    pub text: String,
    /// The unit symbol shown small and muted after the value; empty for none.
    pub unit: String,
}

/// The legend for `plot` with the cursor's `readout` and the host's `statistics` rows
/// (`[label, count, min, max, mean, median, std dev, rms]`, matched by label). Cursor columns
/// appear only for plots read at a position along x, and a statistic that no trace has is
/// left out rather than shown as a column of dashes.
pub fn table(plot: &Plot, readout: &Readout, statistics: &[Vec<String>]) -> Table {
    let (cursor, x_unit, y_units) = units(plot, readout.entries.len());
    let found: Vec<Option<&Vec<String>>> =
        readout.entries.iter().map(|entry| statistics.iter().find(|row| row.first() == Some(&entry.label))).collect();
    let kept: Vec<usize> = (1..=STATISTICS.len())
        .filter(|&i| found.iter().flatten().any(|row| row.get(i).is_some_and(|v| !v.is_empty() && v != "–")))
        .collect();
    let mut columns = if cursor { vec!["X", "Y"] } else { vec![] };
    columns.extend(kept.iter().map(|&i| STATISTICS[i - 1]));
    let rows = readout
        .entries
        .iter()
        .zip(&found)
        .enumerate()
        .map(|(index, (entry, stats))| {
            let y_unit = y_units.get(index).cloned().unwrap_or_default();
            let stat_unit = if matches!(plot, Plot::Histogram(_)) { x_unit.clone() } else { y_unit.clone() };
            let mut cells = vec![];
            if cursor {
                let at = entry.value.is_some();
                cells.push(value(if at { readout.x.clone() } else { None }, &x_unit));
                cells.push(value(entry.value.clone(), &y_unit));
            }
            cells.extend(kept.iter().map(|&i| {
                let text = stats.and_then(|row| row.get(i).cloned()).filter(|v| !v.is_empty());
                // A count has no unit.
                value(text, if i == 1 { "" } else { &stat_unit })
            }));
            Row {
                label: entry.label.clone(),
                color: entry.color,
                cells,
            }
        })
        .collect();
    Table { columns, rows }
}

fn value(text: Option<String>, unit: &str) -> Value {
    match text {
        Some(text) if text != "–" => Value { text, unit: unit.to_owned() },
        _ => Value { text: "–".into(), unit: String::new() },
    }
}

/// Whether the plot is read at a cursor position, its x unit, and each entry's y unit.
fn units(plot: &Plot, entries: usize) -> (bool, String, Vec<String>) {
    let same = |unit: &str| vec![unit.to_owned(); entries];
    match plot {
        Plot::TimeSeries(p) => {
            let x = if p.axes.time_origin.is_some() {
                String::new()
            } else if p.x_kind == AxisKind::Elapsed {
                "s".into()
            } else {
                p.axes.x_unit.clone()
            };
            // Entries follow the traces; a trace on the right axis reads in its unit.
            let y = (0..entries)
                .map(|i| match p.y.get(i) {
                    Some(t) if t.axis == TraceAxis::Right => p.axes.right_unit.clone(),
                    _ => p.axes.y_unit.clone(),
                })
                .collect();
            (true, x, y)
        }
        Plot::FrequencySeries(p) => {
            (true, if p.axes.x_unit.is_empty() { "Hz".into() } else { p.axes.x_unit.clone() }, same(&p.axes.y_unit))
        }
        Plot::Xy(p) => (true, p.axes.x_unit.clone(), same(&p.axes.y_unit)),
        Plot::XyInterval(p) => (true, p.axes.x_unit.clone(), same(&p.axes.y_unit)),
        Plot::Histogram(p) => (false, p.axes.x_unit.clone(), same("")),
        Plot::Bar(p) => (false, String::new(), same(&p.axes.y_unit)),
        Plot::BoxPlot(p) => (false, String::new(), same(&p.axes.y_unit)),
        Plot::Contour(p) => (false, p.axes.x_unit.clone(), same(&p.axes.y_unit)),
        Plot::GridChart(_) | Plot::HeatStrip(_) | Plot::Pie(_) => (false, String::new(), same("")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Axes, Histogram, TimeSeries};
    use crate::scene::ReadoutEntry;

    fn readout(labels: &[&str]) -> Readout {
        Readout {
            x: Some("1.5".into()),
            entries: labels
                .iter()
                .map(|l| ReadoutEntry {
                    label: (*l).into(),
                    color: Color::hex(0),
                    value: Some("2".into()),
                })
                .collect(),
        }
    }

    #[test]
    fn histograms_drop_cursor_columns_and_carry_the_binned_unit() {
        let plot = Plot::Histogram(Histogram {
            axes: Axes { x_unit: "m".into(), ..Default::default() },
            ..Default::default()
        });
        let stats = vec![vec!["Distance".into(), "12".into(), "1".into(), "9".into(), "4".into(), "–".into(), "–".into(), "–".into()]];
        let table = table(&plot, &readout(&["Distance"]), &stats);
        assert_eq!(table.columns, vec!["Count", "Min", "Max", "Mean"]);
        assert_eq!(table.rows[0].cells[0], Value { text: "12".into(), unit: String::new() });
        assert_eq!(table.rows[0].cells[1], Value { text: "1".into(), unit: "m".into() });
    }

    #[test]
    fn time_series_read_elapsed_seconds_and_drop_empty_statistics() {
        let plot = Plot::TimeSeries(TimeSeries {
            x_kind: AxisKind::Elapsed,
            axes: Axes { y_unit: "V".into(), ..Default::default() },
            ..Default::default()
        });
        let table = table(&plot, &readout(&["Rail"]), &[]);
        assert_eq!(table.columns, vec!["X", "Y"]);
        assert_eq!(table.rows[0].cells[0].unit, "s");
        assert_eq!(table.rows[0].cells[1], Value { text: "2".into(), unit: "V".into() });
    }
}
