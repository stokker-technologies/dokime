// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Project plot descriptors and host columns without renderer dependencies.

use crate::format::{self, number, numeric, seconds, value};
use dokime_plots as p;
use dokime_protocol::{
    host::{
        PromptView,
        plots::{plot_analysis_result::Kind as Analysis, *},
    },
    model::{data_expression::Kind, *},
};
use std::collections::{BTreeMap, HashMap};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

pub mod live;
pub mod placeholder;
pub mod traces;

/// The Time Window choices a document and its plots offer, in seconds; `None` is the whole run.
pub const WINDOWS: [Option<f64>; 6] = [Some(1.), Some(10.), Some(60.), Some(300.), Some(3600.), None];

pub fn window_label(window: Option<f64>) -> String {
    match window {
        None => "All".into(),
        Some(s) if s >= 3600. => format!("{} h", s / 3600.),
        Some(s) if s >= 300. => format!("{} min", s / 60.),
        Some(s) => format!("{s} s"),
    }
}

/// How `plot` shows the last `window` seconds of its data. Only a linear time axis has them; `x_key`
/// names what the x axis carries.
pub fn window_mode(plot: &p::Plot, x_key: &str, window: Option<f64>) -> p::Mode {
    let time = matches!(x_key, "timestamp" | "elapsed_s");
    let linear = match plot {
        p::Plot::TimeSeries(p) => !p.axes.log_x,
        p::Plot::Xy(p) => time && !p.axes.log_x,
        p::Plot::XyInterval(p) => time && !p.axes.log_x,
        p::Plot::Contour(p) => time && !p.axes.log_x,
        _ => false,
    };
    window.filter(|_| linear).map_or(p::Mode::Fit, |span| p::Mode::Last { span })
}

pub fn trace_key(e: &DataExpression) -> Option<&str> {
    if !e.label.trim().is_empty() {
        return Some(&e.label);
    }
    match e.kind.as_ref()? {
        Kind::Stream(r) | Kind::Record(r) => Some(&r.field),
        Kind::Transform(t) => trace_key(t.input.as_ref()?),
        Kind::Aggregate(a) => trace_key(a.input.as_ref()?),
        Kind::Arithmetic(a) => a.left.as_deref().and_then(trace_key).or_else(|| a.right.as_deref().and_then(trace_key)),
        Kind::Parameter(k) | Kind::Dimension(k) | Kind::Artifact(k) => Some(k),
        _ => None,
    }
}

pub fn ordered_instants<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<&'a str> {
    let mut times = BTreeMap::new();
    for s in values {
        if let Ok(t) = OffsetDateTime::parse(s, &Rfc3339) {
            times.entry(t).or_insert(s);
        }
    }
    times.into_values().collect()
}
pub fn prompt_markers(prompts: &[PromptView], theme: &p::Theme) -> Vec<p::Marker> {
    let mut markers = vec![];
    for view in prompts {
        let Some(prompt) = &view.prompt else { continue };
        let title = prompt.definition.as_ref().and_then(|d| d.metadata.as_ref()).map_or("", |m| &m.label);
        for (kind, t) in [("Asked", prompt.created_at), ("Answered", view.response.as_ref().and_then(|r| r.submitted_at))] {
            if let Some(t) = t {
                markers.push(p::Marker {
                    x: seconds(&t),
                    label: format!("Prompt {kind}: {title}"),
                    color: theme.reference(if kind == "Asked" { 2 } else { 3 }),
                })
            }
        }
    }
    markers.sort_by(|a, b| a.x.total_cmp(&b.x));
    markers
}

pub fn note_markers<'a>(
    notes: impl Iterator<Item = &'a dokime_protocol::host::evidence::OperatorNote>, theme: &p::Theme,
) -> Vec<p::Marker> {
    notes
        .filter_map(|n| {
            Some(p::Marker {
                x: seconds(n.created_at.as_ref()?),
                label: format!("Note: {}", n.message),
                color: theme.reference(1),
            })
        })
        .collect()
}

pub fn add_markers(plot: &mut p::Plot, markers: &[p::Marker]) {
    let axes = match plot {
        p::Plot::TimeSeries(p) => &mut p.axes,
        p::Plot::Xy(p) => &mut p.axes,
        p::Plot::XyInterval(p) => &mut p.axes,
        p::Plot::Contour(p) => &mut p.axes,
        _ => return,
    };
    if let Some(time) = axes.time_origin {
        axes.markers.extend(markers.iter().map(|m| p::Marker { x: m.x - time.epoch_offset, ..m.clone() }));
        axes.markers.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
}

fn reference(e: &DataExpression, lookup: &impl Fn(&str, &str) -> Option<f64>) -> Option<f64> {
    let n = match e.kind.as_ref()? {
        Kind::Stream(r) => lookup(&r.identifier, &r.field)?,
        Kind::Parameter(k) => lookup("", k)?,
        Kind::Literal(v) => numeric(v)?,
        Kind::Arithmetic(a) => {
            let x = reference(a.left.as_ref()?, lookup)?;
            let y = reference(a.right.as_ref()?, lookup)?;
            match a.operator() {
                ArithmeticOperator::Add => x + y,
                ArithmeticOperator::Subtract => x - y,
                ArithmeticOperator::Multiply => x * y,
                ArithmeticOperator::Divide => x / y,
                _ => return None,
            }
        }
        _ => return None,
    };
    n.is_finite().then_some(n)
}
fn color(s: &str, fallback: p::Color) -> p::Color {
    s.trim()
        .strip_prefix('#')
        .filter(|hex| !hex.eq_ignore_ascii_case("60706a"))
        .filter(|s| s.len() == 6)
        .and_then(|s| u32::from_str_radix(s, 16).ok())
        .map_or(fallback, p::Color::hex)
}
fn scale(s: ColorScale) -> p::ColorScale {
    match s {
        ColorScale::Viridis => p::ColorScale::Viridis,
        ColorScale::Inferno => p::ColorScale::Inferno,
        ColorScale::Cividis => p::ColorScale::Cividis,
        _ => p::ColorScale::Thermal,
    }
}
fn numbers(v: &[NullableNumber]) -> p::Column {
    v.iter().map(|n| n.value.unwrap_or(f64::NAN)).collect()
}
fn masked(values: &[f64], valid: &[bool]) -> p::Column {
    values.iter().enumerate().map(|(i, &n)| if valid.get(i) == Some(&false) { f64::NAN } else { n }).collect()
}
fn coordinate(v: &Value) -> f64 {
    match &v.kind {
        Some(value::Kind::Datetime(t)) => seconds(t),
        _ => numeric(v).unwrap_or(f64::NAN),
    }
}
fn axis(expr: Option<&DataExpression>, fallback: &str, unit: &str) -> (String, String) {
    if let Some(e) = expr.filter(|e| !e.label.is_empty()) {
        let key = match &e.kind {
            Some(Kind::Stream(r) | Kind::Record(r)) => &r.field,
            _ => fallback,
        };
        return (e.label.clone(), format::field(key, unit).1);
    }
    format::field(expr.and_then(trace_key).unwrap_or(fallback), unit)
}

/// The trace a series draws. The host sorts its series and names them by the field in the plot's own stream, else
/// by the trace's label, else by the source and field.
fn trace<'a>(plot: &'a Plot, data: &PlotPayload, s: &PlotSeries) -> Option<&'a Trace> {
    let find = |named: &dyn Fn(&DataExpression) -> bool| plot.traces.iter().find(|t| t.y.as_ref().is_some_and(named));
    let own = |y: &DataExpression| {
        let input = match &y.kind {
            Some(Kind::Aggregate(a)) => a.input.as_deref().and_then(|input| input.kind.as_ref()),
            kind => kind.as_ref(),
        };
        matches!(input, Some(Kind::Stream(r)) if r.identifier == data.stream && r.field == s.key)
    };
    let sourced = |y: &DataExpression| match &y.kind {
        Some(Kind::Stream(r) | Kind::Record(r)) => y.label.is_empty() && s.key == format!("{} {}", r.identifier, r.field),
        _ => false,
    };
    find(&own).or_else(|| find(&|y| trace_key(y) == Some(&s.key))).or_else(|| find(&sourced))
}

fn name(plot: &Plot, data: &PlotPayload, s: &PlotSeries) -> String {
    if data.series_by.is_some() || plot.series_by.is_some() || plot.facet.is_some() || plot.kind() == PlotKind::HeatStrip {
        return s.label.clone();
    }
    if let Some(y) = trace(plot, data, s).and_then(|t| t.y.as_ref())
        && !y.label.is_empty()
    {
        return y.label.clone();
    }
    if plot.traces.len() == 1
        && let Some(m) = &plot.metadata
        && !m.label.is_empty()
    {
        return m.label.clone();
    }
    if s.label.is_empty() || s.label == s.key { format::field(&s.key, s.unit.as_deref().unwrap_or_default()).0 } else { s.label.clone() }
}
fn categories(plot: &Plot, data: &PlotPayload, frame: &PlotFrame) -> (Vec<String>, Vec<p::CategorySeries>) {
    let mut keys = HashMap::new();
    let mut labels = vec![];
    for c in &frame.series {
        for v in &c.x {
            let label = value(v, None);
            keys.entry(label.clone()).or_insert_with(|| {
                labels.push(label);
                labels.len() - 1
            });
        }
    }
    let series = data
        .series
        .iter()
        .zip(&frame.series)
        .map(|(s, c)| {
            let mut values = vec![f64::NAN; labels.len()];
            for (x, y) in c.x.iter().zip(&c.y) {
                values[keys[&value(x, None)]] = y.value.unwrap_or(f64::NAN)
            }
            p::CategorySeries {
                label: name(plot, data, s),
                values: values.into(),
            }
        })
        .collect();
    (labels, series)
}

/// Recover the descriptor from a bound card, including references evaluated at the document cut.
pub fn descriptor(definition: &dokime_protocol::host::DocumentPlotDefinition) -> Option<Plot> {
    let r = definition.request.as_ref()?;
    let mut plot = Plot {
        metadata: definition.metadata.clone(),
        kind: r.plot_type,
        x: r.x_expression.clone(),
        series_by: r.series_by_expression.clone(),
        unit: r.histogram.as_ref().and_then(|h| h.unit.clone()).or_else(|| r.unit.clone()).unwrap_or_default(),
        marker_records: r.marker_record_types.clone(),
        arrangement: r.arrangement,
        pareto: r.pareto,
        hole: r.hole,
        interval: r.xy_interval,
        reduction: r.reduction,
        render: r.render,
        grid: r.grid.clone(),
        style: r.style,
        x_scale: r.x_scale,
        y_scale: r.y_scale,
        display_points: r.max_points.and_then(|x| x.try_into().ok()),
        cell: r.cell_expression.clone(),
        facet: r.facet_expression.clone(),
        sample_rate_hz: r.fft.as_ref().and_then(|f| f.sample_rate_hz),
        input_samples: r.fft.as_ref().and_then(|f| f.input_samples),
        histogram_bins: r.histogram.as_ref().and_then(|h| h.bins.try_into().ok()),
        filters: r
            .filters
            .iter()
            .map(|f| DocumentFilter {
                expression: f.expression.clone(),
                operator: f.operator,
                value: f.value.clone(),
            })
            .collect(),
        traces: definition.traces.clone(),
        ..Default::default()
    };
    if let Some(p) = &definition.presentation {
        if let Some(unit) = p.histogram.as_ref().and_then(|h| h.unit.as_ref()) {
            plot.unit.clone_from(unit);
        }
        let expr = |v: &Option<dokime_protocol::host::PlotReferenceValue>| {
            let v = v.as_ref()?;
            v.constant
                .map(|n| DataExpression {
                    kind: Some(Kind::Literal(Value { kind: Some(value::Kind::Number(n)) })),
                    ..Default::default()
                })
                .or_else(|| v.expression.clone())
        };
        if p.style != 0 {
            plot.style = p.style
        }
        plot.reference_lines = p
            .reference_lines
            .iter()
            .map(|l| ReferenceLine {
                value: expr(&l.value),
                label: l.label.clone().unwrap_or_default(),
                color: l.color.clone(),
            })
            .collect();
        plot.reference_bands = p
            .reference_bands
            .iter()
            .map(|b| ReferenceBand {
                min: expr(&b.min),
                max: expr(&b.max),
                center: expr(&b.center),
                tolerance: expr(&b.tolerance),
                label: b.label.clone().unwrap_or_default(),
                color: b.color.clone(),
            })
            .collect();
    }
    Some(plot)
}

pub fn placeholder(data: &PlotPayload) -> Option<(&str, &str)> {
    match data.analysis.as_ref().and_then(|a| a.result.as_ref()?.kind.as_ref()) {
        Some(Analysis::Error(e)) => return Some(("Plot Unavailable", &e.message)),
        Some(_) => return None,
        None => (),
    }
    if data
        .frame
        .as_ref()
        .is_some_and(|f| f.point_count > 0 || f.series.iter().any(|c| c.y.iter().any(|v| v.value.is_some_and(f64::is_finite))))
    {
        return None;
    }
    let label = if data.series.iter().any(|s| s.raw_points > 0) { "Unavailable" } else { "Waiting for Samples" };
    Some((label, "No numeric samples are available in the selected window."))
}

fn bin_label(lower: f64, upper: f64, unit: &str, format: Option<&dokime_protocol::host::ValueFormat>) -> String {
    let show = |n| number(n, format, Some(upper - lower));
    let mut label = show(lower);
    if lower != upper {
        label.push_str(" – ");
        label.push_str(&show(upper));
    }
    if !unit.is_empty() {
        label.push(' ');
        label.push_str(unit);
    }
    label
}

fn instant(s: &str) -> Option<f64> {
    Some(OffsetDateTime::parse(s, &Rfc3339).ok()?.unix_timestamp_nanos() as f64 / 1e9)
}

fn capture_origin(data: &PlotPayload, start: Option<f64>) -> Option<f64> {
    let bounds = data
        .frame
        .as_ref()
        .and_then(|f| {
            if let (Some(&from), Some(&to)) = (f.time.first(), f.time.last()) {
                return Some((from, to));
            }
            f.series
                .iter()
                .filter_map(|s| Some((coordinate(s.x.first()?), coordinate(s.x.last()?))))
                .reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))
        })
        .or_else(|| data.bucket_window.map(|w| (w.from, w.to)));
    let (from, to) = bounds?;
    Some(start.filter(|t| (from..=to).contains(t)).unwrap_or(from))
}

fn scan_label(s: &str, summary: &str, origin: Option<f64>) -> p::GridLabel {
    let Some(t) = instant(s) else { return p::GridLabel::Text(if s.is_empty() { summary } else { s }.into()) };
    if let Some(zero) = origin.filter(|&v| v <= t) {
        p::GridLabel::Text(format!("{} s", p::ticks::number(t - zero)))
    } else {
        p::GridLabel::Local((t * 1000.).round() as i64)
    }
}

/// Resolve parameters with an empty stream name and telemetry with its stream and field.
pub fn project(
    plot: &Plot, envelope: &PlotEnvelope, x_format: Option<&dokime_protocol::host::ValueFormat>, append_id: Option<u64>, theme: &p::Theme,
    lookup: impl Fn(&str, &str) -> Option<f64>,
) -> Result<p::Plot, String> {
    let data = envelope.payload.as_ref().ok_or("Plot Unavailable")?;
    let analysis = data.analysis.as_ref().and_then(|a| a.result.as_ref()?.kind.as_ref());
    if let Some(Analysis::Error(e)) = analysis {
        return Err(e.message.clone());
    }
    let title = plot.metadata.as_ref().map_or_else(String::new, |m| m.label.clone());
    let start = data.run_started_at.as_deref().and_then(instant);
    let time_origin = match data.x_key.as_str() {
        "timestamp" => Some(p::TimeAxis {
            zero: capture_origin(data, start).unwrap_or_default(),
            epoch_offset: 0.,
        }),
        "elapsed_s" => start.map(|epoch_offset| p::TimeAxis { zero: 0., epoch_offset }),
        _ => None,
    };
    let time_origin =
        time_origin.filter(|_| matches!(plot.kind(), PlotKind::TimeSeries | PlotKind::Trajectory | PlotKind::Xy | PlotKind::Contour));
    let (x_label, x_unit) = if time_origin.is_some() {
        ("Time".into(), "s".into())
    } else if plot.kind() == PlotKind::FrequencySeries {
        ("Frequency".into(), "Hz".into())
    } else {
        axis(plot.x.as_ref(), &data.x_key, "")
    };
    let field = plot.traces.first().and_then(|t| t.y.as_ref());
    let trace = |i: usize| {
        let named = data.series.get(i).and_then(|s| trace(plot, data, s));
        let i = if data.series_by.as_deref() == Some("Run") { i % plot.traces.len().max(1) } else { i };
        named.or_else(|| plot.traces.get(i)).or_else(|| plot.traces.first())
    };
    let right = |i| trace(i).is_some_and(|t| t.axis() == TraceAxis::Right);
    let common = |axis| {
        let mut units =
            data.series.iter().enumerate().filter(|(i, _)| right(*i) == axis).map(|(_, s)| s.unit.as_deref().unwrap_or_default());
        let u = units.next().unwrap_or_default();
        if units.all(|v| v == u) { u.to_owned() } else { String::new() }
    };
    let y_unit = if plot.kind() == PlotKind::Contour {
        String::new()
    } else if plot.unit.is_empty() {
        common(false)
    } else {
        plot.unit.clone()
    };
    let (derived, y_unit) = axis(field, "", &y_unit);
    let count_y = plot.reduction() == Reduction::Count
        || matches!(field.and_then(|f|f.kind.as_ref()),Some(Kind::Aggregate(a)) if a.kind()==Aggregate::Count);
    let y_label = if count_y {
        "Count".into()
    } else if plot.traces.len() <= 1 {
        if derived == title || derived == "Value" { String::new() } else { derived }
    } else {
        String::new()
    };
    let resolve = |e: &Option<DataExpression>| reference(e.as_ref()?, &lookup);
    let lines = plot
        .reference_lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            Some(p::ReferenceLine {
                value: resolve(&l.value)?,
                label: l.label.clone(),
                color: color(&l.color, theme.reference(i)),
            })
        })
        .collect();
    let bands = plot
        .reference_bands
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let (min, max) = if let (Some(c), Some(t)) = (resolve(&b.center), resolve(&b.tolerance)) {
                (c - t, c + t)
            } else {
                (resolve(&b.min)?, resolve(&b.max)?)
            };
            Some(p::ReferenceBand {
                min,
                max,
                label: b.label.clone(),
                color: color(&b.color, theme.reference(i)),
            })
        })
        .collect();
    let mut kinds = HashMap::new();
    let markers = data
        .markers
        .iter()
        .filter_map(|m| {
            let next = kinds.len();
            let i = plot
                .marker_records
                .iter()
                .position(|k| k == &m.record_type)
                .unwrap_or_else(|| *kinds.entry(&m.record_type).or_insert(next));
            let x = coordinate(m.x.as_ref()?);
            x.is_finite().then(|| p::Marker {
                x,
                label: match m.label.strip_prefix(&m.record_type) {
                    Some(suffix) if !m.record_type.is_empty() && (suffix.is_empty() || suffix.starts_with(" (")) => {
                        format!("{}{suffix}", format::title(m.record_type.rsplit('.').next().unwrap_or_default()))
                    }
                    _ => m.label.clone(),
                },
                color: color(&m.color, theme.reference(i)),
            })
        })
        .collect();
    let mut axes = p::Axes {
        time_origin,
        count_y,
        x_label: x_label.clone(),
        y_label: y_label.clone(),
        lines,
        bands,
        markers,
        log_x: plot.x_scale() == AxisScale::Log,
        log_y: plot.y_scale() == AxisScale::Log,
        x_unit,
        y_unit,
        right_unit: common(true),
    };
    let style = match plot.style() {
        PlotStyle::Points => p::LineStyle::Points,
        PlotStyle::Step => p::LineStyle::Step,
        PlotStyle::LinePoints => p::LineStyle::LinePoints,
        _ => p::LineStyle::Line,
    };
    let scale_for = |i| scale(trace(i).map_or(ColorScale::Thermal, Trace::color_scale));
    let scale = scale_for(0);
    let label =
        |key: &str| data.series.iter().find(|s| s.key == key).map_or_else(|| format::field(key, &plot.unit).0, |s| name(plot, data, s));
    let frame = || data.frame.as_ref().ok_or("Waiting for Samples".to_owned());
    let traces = || -> Result<Vec<p::Trace>, String> {
        let f = frame()?;
        let time: p::Column = f.time.clone().into();
        if f.series.len() != data.series.len() {
            return Err("Missing plot columns".into());
        }
        data.series
            .iter()
            .zip(&f.series)
            .enumerate()
            .map(|(i, (s, c))| {
                let x = if f.mode() == PlotCartesianMode::Aligned { time.clone() } else { c.x.iter().map(coordinate).collect() };
                if x.len() != c.y.len() {
                    return Err("Mismatched coordinates".into());
                }
                let color_by = trace(i).and_then(|t| t.color.as_ref()).filter(|_| c.color.len() == x.len()).map(|e| p::ColorBy {
                    label: axis(Some(e), "", "").0,
                    values: numbers(&c.color),
                    scale: scale_for(i),
                });
                Ok(p::Trace {
                    label: name(plot, data, s),
                    x,
                    y: numbers(&c.y),
                    band: None,
                    color_by,
                    color: None,
                    axis: if right(i) { p::TraceAxis::Right } else { p::TraceAxis::Left },
                })
            })
            .collect()
    };
    use PlotKind::*;
    Ok(match plot.kind() {
        TimeSeries => p::TimeSeries {
            y: traces()?,
            x_kind: if axes.log_x {
                p::AxisKind::Log
            } else if data.x_key.contains("elapsed") {
                p::AxisKind::Elapsed
            } else {
                p::AxisKind::Value
            },
            axes,
            style,
            title,
            right_label: String::new(),
        }
        .into(),
        FrequencySeries => p::FrequencySeries { axes, title, style, y: traces()? }.into(),
        Xy if plot.interval() == XyInterval::Sigma || matches!(analysis, Some(Analysis::SigmaInterval(_))) => {
            let Some(Analysis::SigmaInterval(a)) = analysis else { return Err("Missing interval analysis".into()) };
            let y = a
                .series
                .iter()
                .map(|s| p::Trace {
                    label: label(&s.key),
                    color: None,
                    color_by: None,
                    axis: p::TraceAxis::Left,
                    x: s.bins.iter().map(|b| b.x).collect(),
                    y: s.bins.iter().map(|b| b.mean).collect(),
                    band: Some(p::Band {
                        low: s.bins.iter().map(|b| b.lower).collect(),
                        high: s.bins.iter().map(|b| b.upper).collect(),
                    }),
                })
                .collect();
            p::XyInterval { title, axes, y }.into()
        }
        Xy | Trajectory => {
            let style = match (plot.kind(), style) {
                (Trajectory, _) | (_, p::LineStyle::Line) => p::XyStyle::Trajectory,
                (_, p::LineStyle::Step) => p::XyStyle::Step,
                (_, p::LineStyle::LinePoints) => p::XyStyle::LinePoints,
                _ => p::XyStyle::Points,
            };
            let frame = frame()?;
            let reduced = envelope.diagnostics.as_ref().is_some_and(|d| d.downsampled)
                || data.series.iter().zip(&frame.series).any(|(s, c)| s.raw_points > c.y.len() as u64);
            p::Xy {
                title: if reduced { format!("{title} · Reduced Data") } else { title },
                axes,
                style,
                times: frame.time.clone().into(),
                append_id,
                y: traces()?,
                shown_until: None,
            }
            .into()
        }
        Contour => {
            let Some(Analysis::Contour(g)) = analysis else { return Err("Missing contour grid".into()) };
            let grid = p::Grid {
                x: g.x_edges.clone().into(),
                y: g.y_edges.clone().into(),
                z: masked(&g.values, &g.valid),
            };
            let (z_label, z_unit) = axis(plot.traces.iter().find_map(|t| t.z.as_ref()), "", &plot.unit);
            let z_label = format::unit(&z_label, &z_unit);
            p::Contour {
                title,
                axes,
                x_label,
                y_label,
                z_label,
                grid,
                scale,
                levels: if plot.render() == ContourRender::Bands { 12 } else { 0 },
            }
            .into()
        }
        Histogram => {
            let Some(Analysis::Histogram(a)) = analysis else { return Err("Missing histogram".into()) };
            axes.x_unit = std::mem::take(&mut axes.y_unit);
            let x = plot.x.as_ref().filter(|e| trace_key(e) != Some("timestamp")).or(field);
            let (x_label, unit) = axis(x, &data.x_key, &axes.x_unit);
            axes.x_unit = unit;
            axes.x_label = x_label.clone();
            axes.y_label = "Count".into();
            let series: Vec<_> = a
                .series
                .iter()
                .map(|s| {
                    let bins = s
                        .bins
                        .iter()
                        .map(|b| p::Bin {
                            lower: b.lower,
                            upper: b.upper,
                            count: b.count,
                        })
                        .collect();
                    p::HistogramSeries { label: label(&s.key), bins }
                })
                .collect();
            let labels = series
                .iter()
                .zip(&a.series)
                .map(|(t, s)| {
                    let format =
                        x_format.or(data.x_format.as_ref()).or_else(|| data.series.iter().find(|v| v.key == s.key)?.format.as_ref());
                    t.bins.iter().map(|b| bin_label(b.lower, b.upper, &axes.x_unit, format)).collect()
                })
                .collect();
            p::Histogram { title, axes, x_label, series, labels }.into()
        }
        BoxPlot => {
            let Some(Analysis::BoxPlot(a)) = analysis else { return Err("Missing box summary".into()) };
            let quantile = |v: &Option<Value>| v.as_ref().and_then(numeric).unwrap_or(f64::NAN);
            p::BoxPlot {
                title,
                axes,
                y_label,
                series: a
                    .series
                    .iter()
                    .map(|s| p::BoxSummary {
                        label: if s.label.is_empty() || s.label == s.key { label(&s.key) } else { s.label.clone() },
                        lower: s.lower_whisker,
                        upper: s.upper_whisker,
                        q1: quantile(&s.q1),
                        median: quantile(&s.median),
                        q3: quantile(&s.q3),
                        outliers: s.outliers.clone().into(),
                    })
                    .collect(),
            }
            .into()
        }
        Bar | HeatStrip => {
            let (categories, series) = categories(plot, data, frame()?);
            if plot.kind() == HeatStrip {
                p::HeatStrip { title, categories, series, scale }.into()
            } else {
                let arrangement = if plot.pareto {
                    p::Arrangement::Pareto
                } else if plot.arrangement() == BarArrangement::Stacked {
                    p::Arrangement::Stacked
                } else {
                    p::Arrangement::Grouped
                };
                p::Bar {
                    title,
                    axes,
                    y_label,
                    categories,
                    series,
                    arrangement,
                }
                .into()
            }
        }
        Pie => {
            let slices = frame()?
                .series
                .iter()
                .flat_map(|s| s.x.iter().zip(&s.y))
                .filter_map(|(v, n)| Some(p::Slice { label: value(v, None), value: n.value? }))
                .collect();
            p::Pie {
                title,
                hole: plot.hole.unwrap_or_default() as f32,
                slices,
            }
            .into()
        }
        GridChart => {
            let Some(Analysis::GridChart(a)) = analysis else { return Err("Missing grid frames".into()) };
            // Numeric frame keys are stored as seconds from the Unix epoch.
            let origin = if plot.grid.as_ref().is_some_and(|g| g.frame.is_some()) { Some(0.) } else { start };
            let labels = |v: &[GridAxisEntry]| v.iter().map(|e| e.label.clone()).collect();
            let frames = a
                .frames
                .iter()
                .map(|f| p::GridFrame {
                    label: scan_label(&f.instant, &a.summary_label, origin),
                    values: masked(&f.values, &f.valid),
                    highlights: f
                        .highlights
                        .iter()
                        .map(|h| p::Highlight {
                            row: h.row as usize,
                            column: h.column as usize,
                            label: h.label.clone(),
                        })
                        .collect(),
                })
                .collect();
            p::GridChart {
                title,
                rows: labels(&a.rows),
                columns: labels(&a.columns),
                frames,
                selected: a.frames.len().saturating_sub(1),
                scale,
            }
            .into()
        }
        Unspecified => return Err("Unknown plot kind".into()),
    })
}
/// Format the host's cells once for both readers. What rounding leaves of a mean, tiny beside the
/// rest of its row, reads as nothing.
pub fn statistics(plot: &Plot, data: &PlotPayload) -> p::legend::Statistics {
    let Some(table) = &data.statistics else { return Default::default() };
    let columns = table.columns.iter().map(|c| c.name.clone()).collect();
    let rows = data
        .series
        .iter()
        .zip(&table.rows)
        .map(|(s, row)| {
            let peak = |unit: &str| {
                let cells =
                    table.columns.iter().zip(&row.cells).filter(|(column, cell)| cell.unit.as_ref().unwrap_or(&column.unit) == unit);
                cells
                    .filter_map(|(_, cell)| match cell.value.as_ref()?.kind {
                        Some(value::Kind::Number(n)) if n.is_finite() => Some(n.abs()),
                        _ => None,
                    })
                    .fold(0., f64::max)
            };
            let cells = table
                .columns
                .iter()
                .zip(&row.cells)
                .map(|(column, cell)| {
                    let Some(v) = &cell.value else { return p::legend::Value { text: "–".into(), unit: String::new() } };
                    let unit = cell.unit.as_ref().unwrap_or(&column.unit).clone();
                    let noise = matches!(v.kind, Some(value::Kind::Number(n)) if n != 0. && n.abs() < peak(&unit) * 1e-12);
                    let text = if noise { "0.00".into() } else { format::measured(v) };
                    p::legend::Value { text, unit }
                })
                .collect();
            p::legend::Trace {
                label: name(plot, data, s),
                unit: s.unit.clone().unwrap_or_default(),
                cells,
            }
        })
        .collect();
    p::legend::Statistics { columns, rows }
}

pub fn request(plot: &Plot, scope: EvidenceScope) -> Result<PlotRequest, String> {
    for expression in plot.x.iter().chain(&plot.series_by).chain(plot.traces.iter().flat_map(|t| t.y.iter().chain(&t.z).chain(&t.color))) {
        expression.validate()?
    }
    let request = PlotRequest {
        plot_id: plot.metadata.as_ref().map(|metadata| metadata.identifier.clone()),
        plot_type: plot.kind,
        style: plot.style,
        x_scale: plot.x_scale,
        y_scale: plot.y_scale,
        scope: Some(scope),
        x_expression: plot.x.clone(),
        y_expressions: plot.traces.iter().filter_map(|trace| trace.y.clone()).collect(),
        z_expression: plot.traces.iter().find_map(|trace| trace.z.clone()),
        color_expressions: if plot.traces.iter().any(|trace| trace.color.is_some()) {
            plot.traces.iter().filter(|trace| trace.y.is_some()).map(|trace| trace.color.clone().unwrap_or_default()).collect()
        } else {
            Vec::new()
        },
        series_by_expression: plot.series_by.clone(),
        filters: plot
            .filters
            .iter()
            .map(|filter| PlotFilter {
                expression: filter.expression.clone(),
                operator: filter.operator,
                value: filter.value.clone(),
            })
            .collect(),
        marker_record_types: plot.marker_records.clone(),
        unit: Some(plot.unit.clone()),
        max_points: plot.display_points.map(u64::from),
        histogram: plot.histogram_bins.map(|bins| PlotHistogramOptions { bins: bins as u64, ..Default::default() }),
        fft: (plot.kind == PlotKind::FrequencySeries as i32).then_some(PlotFftOptions {
            sample_rate_hz: plot.sample_rate_hz,
            input_samples: plot.input_samples,
            ..Default::default()
        }),
        arrangement: plot.arrangement,
        pareto: plot.pareto,
        hole: plot.hole,
        xy_interval: plot.interval,
        reduction: plot.reduction,
        render: plot.render,
        grid: plot.grid.clone(),
        cell_expression: plot.cell.clone(),
        facet_expression: plot.facet.clone(),
        ..Default::default()
    };
    request.validate_plot_options()?;
    Ok(request)
}

/// First, lowest, highest and last finite sample per equal span of x.
pub fn m4_indices(x: &[f64], y: &[f64], buckets: usize) -> Vec<usize> {
    let n = x.len().min(y.len());
    if n == 0 || buckets == 0 {
        return vec![];
    }
    let width = (x[n - 1] - x[0]) / buckets as f64;
    let mut out = vec![];
    let mut start = 0;
    for i in 1..=buckets {
        let end = if i == buckets {
            n
        } else if width > 0. {
            start + x[start..n].partition_point(|v| *v < x[0] + width * i as f64)
        } else {
            i * n / buckets
        };
        let mut samples = (start..end).filter(|&i| y[i].is_finite());
        start = end;
        let Some(first) = samples.next() else { continue };
        let (mut low, mut high, mut last) = (first, first, first);
        for j in samples {
            if y[j] < y[low] {
                low = j
            }
            if y[j] > y[high] {
                high = j
            }
            last = j
        }
        let mut indices = [first, low, high, last];
        indices.sort_unstable();
        for j in indices {
            if out.last() != Some(&j) {
                out.push(j)
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_window_reaches_only_plots_with_a_time_axis() {
        let trace = || p::Trace {
            x: vec![0., 100.].into(),
            y: vec![1., 2.].into(),
            ..Default::default()
        };
        let xy = p::Plot::from(p::Xy { y: vec![trace()], ..Default::default() });
        let mut series = p::TimeSeries { y: vec![trace()], ..Default::default() };
        let last = p::Mode::Last { span: 10. };
        assert_eq!(window_mode(&series.clone().into(), "elapsed_s", Some(10.)), last);
        assert_eq!(window_mode(&xy, "timestamp", Some(10.)), last);
        assert_eq!(window_mode(&xy, "current", Some(10.)), p::Mode::Fit);
        assert_eq!(window_mode(&xy, "timestamp", None), p::Mode::Fit);
        series.axes.log_x = true;
        assert_eq!(window_mode(&series.into(), "elapsed_s", Some(10.)), p::Mode::Fit);
        assert_eq!(WINDOWS.map(window_label), ["1 s", "10 s", "60 s", "5 min", "1 h", "All"]);
    }
    #[test]
    fn statistics_show_two_decimals_and_no_rounding_noise() {
        let cells = |row: &[(&str, value::Kind)]| {
            let data = PlotPayload {
                series: vec![Default::default()],
                statistics: Some(PlotStatistics {
                    columns: row
                        .iter()
                        .map(|(unit, _)| PlotStatisticColumn {
                            unit: (*unit).into(),
                            ..Default::default()
                        })
                        .collect(),
                    rows: vec![PlotStatisticRow {
                        cells: row
                            .iter()
                            .map(|(_, kind)| PlotStatisticCell {
                                value: Some(Value { kind: Some(kind.clone()) }),
                                unit: None,
                            })
                            .collect(),
                    }],
                }),
                ..Default::default()
            };
            statistics(&Plot::default(), &data).rows[0].cells.iter().map(|cell| cell.text.clone()).collect::<Vec<_>>()
        };
        let number = value::Kind::Number;
        let sine = [("", value::Kind::UnsignedInteger(1001)), ("V", number(-325.2691)), ("V", number(230.)), ("V", number(3e-11))];
        assert_eq!(cells(&sine), ["1001", "-325.27", "230", "0.00"]);
        assert_eq!(cells(&[("A", number(2e-11)), ("A", number(4e-11))]), ["2.0e-11", "4.0e-11"]);
    }

    #[test]
    fn histogram_labels_follow_bin_precision() {
        assert_eq!(bin_label(48.62172054839438, 48.64410842394867, "m", None), "48.62 – 48.64 m");
        assert_eq!(bin_label(42., 42., "m", None), "42 m");
    }

    #[test]
    fn capture_clocks_and_scan_labels() {
        let data = PlotPayload {
            frame: Some(PlotFrame { time: vec![1., 8.], ..Default::default() }),
            ..Default::default()
        };
        for origin in [0., 1.8e9] {
            assert_eq!(capture_origin(&data, Some(origin)), Some(1.));
        }
        assert_eq!(capture_origin(&data, Some(2.)), Some(2.));
        let scan = "1970-01-01T00:00:07Z";
        assert_eq!(scan_label(scan, "", Some(0.)), p::GridLabel::Text("7 s".into()));
        assert_eq!(scan_label(scan, "", None), p::GridLabel::Local(7000));
    }

    #[test]
    fn field_names_and_units_preserve_authored_labels() {
        assert_eq!(format::field("ac_voltage_rms_v", "V"), ("AC Voltage RMS".into(), "V".into()));
        assert_eq!(format::field("dc_current_a", ""), ("DC Current".into(), "A".into()));
        assert_eq!(format::field("phase_a", "V").0, "Phase A");
        let y = DataExpression {
            label: "ac at A".into(),
            ..Default::default()
        };
        assert_eq!(axis(Some(&y), "", "V").0, "ac at A");
    }

    #[test]
    fn buckets_and_instants() {
        let x = [0., 1., 2., 3., 4., 5.];
        assert_eq!(m4_indices(&x, &[3., 9., f64::NAN, 1., 4., 5.], 1), [0, 1, 3, 5]);
        assert!(m4_indices(&x, &[f64::NAN; 6], 2).is_empty());
        let a = "2026-01-01T00:00:00.000000001Z";
        let b = "2026-01-01T00:00:00.000000002Z";
        assert_eq!(ordered_instants([b, a, "invalid", a]), [a, b]);
    }
    #[test]
    fn aligned_series_keep_gaps_and_axes() {
        let y = DataExpression {
            label: "Power".into(),
            kind: Some(Kind::Stream(FieldReference {
                identifier: "s".into(),
                field: "p".into(),
            })),
        };
        let plot = Plot {
            kind: PlotKind::TimeSeries as i32,
            traces: vec![Trace {
                y: Some(y),
                axis: TraceAxis::Right as i32,
                ..Default::default()
            }],
            ..Default::default()
        };
        let req = request(&plot, EvidenceScope::default()).unwrap();
        assert_eq!(trace_key(&req.y_expressions[0]), Some("Power"));
        let series = vec![PlotSeries {
            key: "Power".into(),
            unit: Some("W".into()),
            ..Default::default()
        }];
        let frame = PlotFrame {
            mode: Some(PlotCartesianMode::Aligned as i32),
            time: vec![0., 1.],
            series: vec![PlotColumn {
                y: vec![NullableNumber { value: Some(1.) }, NullableNumber::default()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let env = PlotEnvelope {
            payload: Some(PlotPayload {
                series,
                frame: Some(frame),
                ..Default::default()
            }),
            ..Default::default()
        };
        let p::Plot::TimeSeries(t) = project(&plot, &env, None, None, &p::Theme::light(), |_, _| None).unwrap() else { panic!() };
        assert_eq!(t.axes.right_unit, "W");
        assert_eq!(t.y[0].axis, p::TraceAxis::Right);
        assert!(t.y[0].y[1].is_nan());
    }

    #[test]
    fn labelled_traces_keep_their_axis_and_name_in_any_order() {
        let trace = |stream: &str, field: &str, label: &str, axis| Trace {
            y: Some(DataExpression {
                label: label.into(),
                kind: Some(Kind::Stream(FieldReference {
                    identifier: stream.into(),
                    field: field.into(),
                })),
            }),
            axis: axis as i32,
            ..Default::default()
        };
        // The Host Answers in the Order of Its Field Names, Not of the Traces
        let drawn = |traces: Vec<Trace>, keys: [&str; 2]| {
            let plot = Plot {
                kind: PlotKind::TimeSeries as i32,
                traces,
                ..Default::default()
            };
            let envelope = PlotEnvelope {
                payload: Some(PlotPayload {
                    stream: "supply".into(),
                    series: keys
                        .map(|key| PlotSeries {
                            key: key.into(),
                            label: key.into(),
                            ..Default::default()
                        })
                        .into(),
                    frame: Some(PlotFrame {
                        mode: Some(PlotCartesianMode::Aligned as i32),
                        time: vec![0.],
                        series: vec![
                            PlotColumn {
                                y: vec![NullableNumber { value: Some(1.) }],
                                ..Default::default()
                            };
                            2
                        ],
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let p::Plot::TimeSeries(plot) = project(&plot, &envelope, None, None, &p::Theme::light(), |_, _| None).unwrap() else {
                panic!()
            };
            plot.y.iter().map(|trace| (trace.label.clone(), trace.axis)).collect::<Vec<_>>()
        };
        let labelled = vec![trace("supply", "voltage", "Rail", TraceAxis::Left), trace("supply", "current", "Load", TraceAxis::Right)];
        assert_eq!(drawn(labelled, ["current", "voltage"]), [("Load".into(), p::TraceAxis::Right), ("Rail".into(), p::TraceAxis::Left)]);
        let namesakes = vec![trace("supply", "value", "", TraceAxis::Left), trace("load", "value", "", TraceAxis::Right)];
        let axes = drawn(namesakes, ["load value", "value"]).into_iter().map(|(_, axis)| axis).collect::<Vec<_>>();
        assert_eq!(axes, [p::TraceAxis::Right, p::TraceAxis::Left]);
    }

    #[test]
    fn reduced_xy_connects_default_samples_but_respects_explicit_points() {
        let samples = 1500;
        let times = (0..samples).map(|i| i as f64 * 0.256);
        let envelope = PlotEnvelope {
            payload: Some(PlotPayload {
                series: vec![PlotSeries {
                    raw_points: samples * 256,
                    ..Default::default()
                }],
                frame: Some(PlotFrame {
                    mode: Some(PlotCartesianMode::Faceted as i32),
                    series: vec![PlotColumn {
                        x: times.clone().map(|x| Value { kind: Some(value::Kind::Number(x)) }).collect(),
                        y: times
                            .map(|x| NullableNumber {
                                value: Some((std::f64::consts::TAU * 50. * x).sin()),
                            })
                            .collect(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let theme = p::Theme::light();
        for style in [PlotStyle::Unspecified, PlotStyle::Points] {
            let descriptor = Plot {
                kind: PlotKind::Xy as i32,
                style: style as i32,
                ..Default::default()
            };
            let model = project(&descriptor, &envelope, None, None, &theme, |_, _| None).unwrap();
            let scene = p::scene::build(p::scene::Frame {
                plot: &model,
                theme: &theme,
                viewport: &mut p::Viewport::new(p::Mode::Fit),
                size: [480., 260.],
                scale: 1.,
                zoom: 1.,
                hover: None,
                lag: None,
                cache: &mut Default::default(),
            });
            let image = scene
                .data
                .iter()
                .find_map(|item| match item {
                    p::scene::Primitive::Image { raster, .. } => Some(raster),
                    _ => None,
                })
                .unwrap();
            let painted = image.rgba.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 0).count();
            assert_eq!(painted > image.rgba.len() / 8, style == PlotStyle::Unspecified);
            assert!(model.title().contains("Reduced Data"));
        }
    }
}
