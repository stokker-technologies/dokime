//! The legend table under a plot, shared by the app and the report: which columns a plot kind
//! shows and the unit beside every value.

use crate::Color;
use crate::model::{AxisKind, Plot, TraceAxis};
use crate::scene::Readout;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Statistics {
    pub columns: Vec<String>,
    pub rows: Vec<Trace>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub label: String,
    pub unit: String,
    pub cells: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Table {
    /// Column titles after the trace column.
    pub columns: Vec<String>,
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

/// Host rows and cursor entries both follow trace order. Grids have no cursor entries.
pub fn table(plot: &Plot, readout: &Readout, statistics: &Statistics) -> Table {
    let (cursor, x_unit, y_units) = units(plot, readout.entries.len());
    let mut columns = if cursor { vec!["X".into(), "Y".into()] } else { vec![] };
    columns.extend_from_slice(&statistics.columns);
    let rows = (0..readout.entries.len().max(statistics.rows.len()))
        .map(|i| {
            let entry = readout.entries.get(i);
            let trace = statistics.rows.get(i);
            let mut cells = Vec::new();
            if cursor {
                let y = entry.and_then(|e| e.value.clone());
                let unit = trace.map(|t| &t.unit).filter(|u| !u.is_empty()).or_else(|| y_units.get(i));
                cells.push(value(y.as_ref().and(readout.x.clone()), &x_unit));
                cells.push(value(y, unit.map_or("", String::as_str)));
            }
            if let Some(t) = trace {
                cells.extend_from_slice(&t.cells);
            }
            Row {
                label: entry.map(|e| e.label.clone()).or_else(|| trace.map(|t| t.label.clone())).unwrap_or_default(),
                color: entry.map_or(Color::hex(0x808080), |e| e.color),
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
        _ => (false, String::new(), Vec::new()),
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
        let stats = Statistics {
            columns: vec!["Count".into(), "Mean".into()],
            rows: vec![Trace {
                cells: vec![value(Some("12".into()), ""), value(Some("1".into()), "m")],
                ..Default::default()
            }],
        };
        let table = table(&plot, &readout(&["Distance"]), &stats);
        assert_eq!(table.columns, vec!["Count", "Mean"]);
        assert_eq!(table.rows[0].cells[0], Value { text: "12".into(), unit: String::new() });
        assert_eq!(table.rows[0].cells[1], Value { text: "1".into(), unit: "m".into() });
    }

    #[test]
    fn grids_show_the_host_table_without_cursor_entries() {
        let stats = Statistics {
            columns: vec!["Cell Count".into()],
            rows: vec![Trace {
                label: "Pressure".into(),
                cells: vec![value(Some("4".into()), "")],
                ..Default::default()
            }],
        };
        let table = table(&Plot::GridChart(Default::default()), &readout(&[]), &stats);
        assert_eq!(table.columns, ["Cell Count"]);
        assert_eq!(table.rows[0].label, "Pressure");
        assert_eq!(table.rows[0].cells[0].text, "4");
    }

    #[test]
    fn duplicate_labels_keep_their_own_readings_and_units() {
        let stats = Statistics {
            columns: vec!["Mean".into()],
            rows: [("3", "V"), ("7", "A")]
                .map(|(n, u)| Trace {
                    label: "Supply".into(),
                    unit: u.into(),
                    cells: vec![value(Some(n.into()), u)],
                })
                .into(),
        };
        let table = table(&Plot::TimeSeries(Default::default()), &readout(&["Supply", "Supply"]), &stats);
        assert_eq!(table.rows[1].cells[1].unit, "A");
        assert_eq!(table.rows[1].cells[2], value(Some("7".into()), "A"));
    }

    #[test]
    fn time_series_read_elapsed_seconds_and_drop_empty_statistics() {
        let plot = Plot::TimeSeries(TimeSeries {
            x_kind: AxisKind::Elapsed,
            axes: Axes { y_unit: "V".into(), ..Default::default() },
            ..Default::default()
        });
        let table = table(&plot, &readout(&["Rail"]), &Statistics::default());
        assert_eq!(table.columns, vec!["X", "Y"]);
        assert_eq!(table.rows[0].cells[0].unit, "s");
        assert_eq!(table.rows[0].cells[1], Value { text: "2".into(), unit: "V".into() });
    }
}
