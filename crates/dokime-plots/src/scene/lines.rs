// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
// === Time Series === //

/// One trace reduced to its visible columns.
struct Reduction {
    line: Reduced,
    band: Option<(Reduced, Reduced)>,
}

pub(super) fn time_series(plot: &TimeSeries, frame: Frame<'_>) -> Scene {
    let mut projected = plot.clone();
    if projected.x_kind == AxisKind::Elapsed && projected.axes.time_origin.is_none() {
        projected.axes.x_label = "Elapsed Time".into();
        projected.axes.x_unit = "s".into();
    }
    let axes = &projected.axes;
    if axes.log_x {
        projected.x_kind = AxisKind::Log;
    }
    for (i, t) in projected.y.iter_mut().enumerate() {
        if frame.viewport.hidden.contains(i) {
            t.x = Column::default();
            t.y = Column::default();
            t.band = None;
            continue;
        }
        t.x = frame.cache.project(&t.x, axes.log_x);
        t.y = frame.cache.project(&t.y, axes.log_y);
        if let Some(b) = &mut t.band {
            b.low = frame.cache.project(&b.low, axes.log_y);
            b.high = frame.cache.project(&b.high, axes.log_y);
        }
    }
    let plot = &projected;
    let bottom = if axes.x_label.is_empty() && axes.x_unit.is_empty() && axes.time_origin.is_none() { ROW + 4. } else { ROW * 2. + 4. };
    let Frame { viewport, size, theme, hover, lag, .. } = frame;
    let mut scene = Scene::default();
    let x_extent = plot.y.iter().map(|trace| ends(&trace.x)).fold(None, union);
    viewport.track_x(x_extent);

    let has_right = plot.y.iter().any(|trace| trace.axis == TraceAxis::Right);
    let estimate = area(size, 60.0, 48.0, if has_right { 48.0 } else { 0.0 }, bottom);
    let visible = viewport.x;
    let fitted = viewport.fitted_x();
    let mut seen = Extent::default();
    for trace in &plot.y {
        let indices = decimate::visible_indices(&trace.x, fitted);
        let mut bounds = |values: &Column| {
            if indices.len() == values.len() { frame.cache.extent(values) } else { extent(values.get(indices.clone()).unwrap_or_default()) }
        };
        let mut range = bounds(&trace.y);
        if let Some(band) = &trace.band {
            range = union(range, union(bounds(&band.low), bounds(&band.high)));
        }
        match trace.axis {
            TraceAxis::Left => seen.y = union(seen.y, range),
            TraceAxis::Right => seen.right = union(seen.right, range),
        }
    }
    viewport.track_y(seen);

    // Hovered values fill the legend, so the cursor's x is needed before the header.
    let left_ticks = ticks::ticks(viewport.y, (estimate.h / 40.0).max(2.0) as usize, vertical_kind(axes));
    let right_ticks =
        if has_right { ticks::ticks(viewport.right, (estimate.h / 40.0).max(2.0) as usize, vertical_kind(axes)) } else { Vec::new() };
    let left = gutter(&left_ticks) + 6.0;
    let right = if has_right { gutter(&right_ticks) + 6.0 } else { 0.0 };
    let provisional = area(size, estimate.y, left, right, bottom);
    let hover_x = hover
        .filter(|point| point[0] >= provisional.x && point[0] <= provisional.right() && point[1] >= 0.0 && point[1] <= size[1])
        .map(|point| {
            Mapping {
                area: provisional,
                x: viewport.x,
                y: viewport.y,
            }
            .data_x(point[0])
        });
    let hovered: Vec<Option<(f64, f64)>> = plot.y.iter().map(|trace| hover_x.and_then(|x| nearest(trace, x))).collect();
    let reading = |trace: &Trace, y: f64| {
        let (axis, ticks) = if trace.axis == TraceAxis::Right { (viewport.right, &right_ticks) } else { (viewport.y, &left_ticks) };
        ticks::reading(y, axis.span(), vertical_kind(axes), ticks)
    };
    let entries = plot
        .y
        .iter()
        .zip(&hovered)
        .enumerate()
        .map(|(index, (trace, point))| Entry {
            label: trace.label.clone(),
            color: trace_color(trace, index, theme),
            value: point.map(|(_, y)| reading(trace, y)),
        })
        .collect();
    let (top, footer) = layout(
        &Header {
            title: plot.title.clone(),
            entries,
            left_label: unit(&plot.axes.y_label, &plot.axes.y_unit),
            right_label: unit(&plot.right_label, &axes.right_unit),
        },
        size,
        left,
        theme,
        &mut scene,
        viewport,
    );
    let mut over = std::mem::take(&mut scene.over);
    let area = area(size, top + marker_height(axes), left, right, bottom + footer);
    let mapping = Mapping { area, x: viewport.x, y: viewport.y };
    let right_mapping = Mapping { y: viewport.right, ..mapping };
    let x_ticks = ticks::x_ticks(viewport.x, (area.w / 90.0).max(2.0) as usize, plot.x_kind, plot.axes.time_origin);

    let under = vec![grid_lines(&mapping, &x_ticks, &left_ticks, theme)];
    let columns = (area.w * frame.scale).ceil() as usize;
    let stroke = if matches!(plot.style, LineStyle::Line | LineStyle::LinePoints) { f64::from(LINE_WIDTH * frame.scale) } else { 0. };
    let reductions: Vec<Reduction> = plot
        .y
        .par_iter()
        .map(|trace| Reduction {
            line: decimate::reduce_columns(&trace.x, &trace.y, visible, columns, stroke),
            band: trace.band.as_ref().map(|band| {
                (decimate::reduce(&trace.x, &band.low, visible, columns), decimate::reduce(&trace.x, &band.high, visible, columns))
            }),
        })
        .collect();
    let mut data = Vec::new();
    for (index, (trace, reduction)) in plot.y.iter().zip(&reductions).enumerate() {
        if viewport.hidden.contains(index) {
            continue;
        }
        let mapping = if trace.axis == TraceAxis::Right { &right_mapping } else { &mapping };
        let color = trace_color(trace, index, theme);
        if let Some((low, high)) = &reduction.band {
            data.extend(band(low, high, mapping, color.with_alpha(0.18)));
        }
        data.extend(series(&reduction.line, mapping, color, plot.style, area.w / columns as f32));
    }

    tick_labels(&left_ticks, |value| [area.x - 6.0, mapping.sy(value)], Align::End, Align::Center, theme, &mut over);
    tick_labels(&right_ticks, |value| [area.right() + 6.0, right_mapping.sy(value)], Align::Start, Align::Center, theme, &mut over);
    x_labels(&x_ticks, &mapping, theme, &mut over);
    crosshair(area, hover, theme, &mut over);
    if let Some(x) = hover_x {
        let pixel = mapping.sx(x);
        for (index, (trace, point)) in plot.y.iter().zip(&hovered).enumerate() {
            let Some((x, y)) = *point else { continue };
            if viewport.hidden.contains(index) {
                continue;
            }
            let mapping = if trace.axis == TraceAxis::Right { &right_mapping } else { &mapping };
            over.push(Primitive::Dot {
                center: mapping.point(x, y),
                radius: 3.5,
                color: trace_color(trace, index, theme),
            });
        }
        let label = ticks::cursor(x, viewport.x.span(), plot.x_kind, plot.axes.time_origin, &x_ticks, frame.cache.local_time);
        scene.readout.x = Some(label.clone());
        // The chip reads with units: seconds on an elapsed axis, the trace's axis unit for y.
        let with = |text: String, unit: &str| if unit.is_empty() { text } else { format!("{text} {unit}") };
        let x_unit = match (plot.axes.time_origin, plot.x_kind) {
            (Some(_), _) => "",
            (None, AxisKind::Elapsed) => "s",
            _ => plot.axes.x_unit.as_str(),
        };
        let label = with(label, x_unit);
        let label = if let [Some((_, y))] = hovered.as_slice() {
            let y_unit = if plot.y[0].axis == TraceAxis::Right { &plot.axes.right_unit } else { &plot.axes.y_unit };
            format!("{label} · {}", with(reading(&plot.y[0], *y), y_unit))
        } else {
            label
        };
        let width = text_width(&label, FONT) + 14.0;
        let rect = Rect {
            x: (pixel - width / 2.0).min(size[0] - width).max(0.),
            y: area.bottom() - ROW - 3.,
            w: width,
            h: ROW,
        };
        over.push(Primitive::Rect { rect, color: theme.foreground });
        over.push(text([rect.x + width / 2., rect.y + 2.0], &label, FONT, theme.background, Align::Center, Align::Start));
    }
    over.push(text(
        [area.x + area.w / 2., area.bottom() + ROW + 4.],
        &x_title(&plot.axes.x_label, &plot.axes),
        FONT,
        theme.muted,
        Align::Center,
        Align::Start,
    ));
    lag_notice(lag, area, theme, &mut over);
    scene.area = area;
    scene.under = under;
    scene.data = data;
    scene.over = over;
    guides(&mut scene, mapping, &plot.axes, hover, theme);
    scene
}

/// The trace's point nearest `x`.
fn nearest(trace: &Trace, x: f64) -> Option<(f64, f64)> {
    let index = trace.x.partition_point(|value| !value.is_finite() || *value < x);
    [index.checked_sub(1), Some(index)]
        .into_iter()
        .flatten()
        .filter(|index| *index < trace.x.len().min(trace.y.len()) && trace.x[*index].is_finite() && trace.y[*index].is_finite())
        .min_by(|a, b| (trace.x[*a] - x).abs().total_cmp(&(trace.x[*b] - x).abs()))
        .map(|index| (trace.x[index], trace.y[index]))
}

/// A reduced trace as lines where it is sparse and filled column spans where it is dense.
fn series(reduced: &Reduced, mapping: &Mapping, color: Color, style: LineStyle, width: f32) -> Vec<Primitive> {
    if style == LineStyle::Bars {
        return bars(reduced, mapping, color, width);
    }
    match reduced {
        Reduced::Points(points) => {
            let points: Vec<_> = points.iter().map(|[x, y]| if y.is_finite() { mapping.point(*x, *y) } else { [f32::NAN; 2] }).collect();
            let mut data = Vec::new();
            if matches!(style, LineStyle::Points | LineStyle::LinePoints) {
                data.extend(points.iter().filter(|p| p[1].is_finite()).map(|&center| Primitive::Dot { center, radius: DOT_RADIUS, color }));
            }
            if style != LineStyle::Points {
                let points = if style == LineStyle::Step { steps(&points) } else { points };
                data.push(Primitive::Line { points, color, width: LINE_WIDTH });
            }
            data
        }
        Reduced::Envelope(columns) if matches!(style, LineStyle::Points | LineStyle::Step) => {
            let points = columns.iter().flat_map(|[x, low, high]| [[*x, *low], [*x, *high]]).collect();
            series(&Reduced::Points(points), mapping, color, style, width)
        }
        Reduced::Envelope(columns) => {
            // Adjacent columns overlap where the data is continuous, so the spans read as a line.
            let runs = columns.split(|column| column[1].is_nan());
            runs.filter(|run| !run.is_empty())
                .map(|run| {
                    let mut points = Vec::with_capacity(run.len() * 4);
                    let mut span = |&[x, low, high]: &[f64; 3], upper: bool| {
                        let (top, bottom) = (mapping.sy(high), mapping.sy(low));
                        let grow = ((LINE_WIDTH - (bottom - top)) * 0.5).max(0.);
                        let (half, y) = if upper { (width / 2., top - grow) } else { (-width / 2., bottom + grow) };
                        points.extend([[mapping.sx(x) - half, y], [mapping.sx(x) + half, y]]);
                    };
                    for column in run {
                        span(column, true);
                    }
                    for column in run.iter().rev() {
                        span(column, false);
                    }
                    Primitive::Fill { points, color }
                })
                .collect()
        }
    }
}

/// Bars from zero (or the axis floor) to each value; neighbours a column apart share no gap,
/// wider spacing leaves a fifth of it between bars.
fn bars(reduced: &Reduced, mapping: &Mapping, color: Color, column: f32) -> Vec<Primitive> {
    let area = mapping.area;
    let base = mapping.sy(0.).clamp(area.y, area.bottom());
    let tops: Vec<(f64, f64)> = match reduced {
        Reduced::Points(points) => points.iter().map(|[x, y]| (*x, *y)).collect(),
        Reduced::Envelope(columns) => {
            columns.iter().map(|[x, low, high]| (*x, if high.abs() >= low.abs() { *high } else { *low })).collect()
        }
    };
    let tops: Vec<_> = tops.into_iter().filter(|(x, y)| x.is_finite() && y.is_finite()).collect();
    let spacing = tops.windows(2).map(|w| mapping.sx(w[1].0) - mapping.sx(w[0].0)).fold(f32::INFINITY, f32::min);
    let width = if spacing.is_finite() { (spacing * 0.8).max(column).max(1.) } else { column.max(3.) };
    tops.into_iter()
        .map(|(x, y)| {
            let (x, top) = (mapping.sx(x), mapping.sy(y));
            Primitive::Rect {
                rect: Rect {
                    x: x - width / 2.,
                    y: top.min(base),
                    w: width,
                    h: (base - top).abs().max(1.),
                },
                color,
            }
        })
        .collect()
}

/// The spread between a band's low and high reductions, as filled polygons.
fn band(low: &Reduced, high: &Reduced, mapping: &Mapping, color: Color) -> Vec<Primitive> {
    let column = |reduced: &Reduced, pick_high: bool| -> Vec<[f64; 2]> {
        match reduced {
            Reduced::Points(points) => points.clone(),
            Reduced::Envelope(columns) => columns.iter().map(|c| [c[0], if pick_high { c[2] } else { c[1] }]).collect(),
        }
    };
    let (low, high) = (column(low, false), column(high, true));
    let spans: Vec<(f32, f32, f32)> =
        low.iter().zip(&high).map(|(low, high)| (mapping.sx(low[0]), mapping.sy(high[1]), mapping.sy(low[1]))).collect();
    spans
        .split(|(_, top, bottom)| !(top.is_finite() && bottom.is_finite()))
        .filter(|run| run.len() > 1)
        .map(|run| polygon(run, color))
        .collect()
}

/// A polygon along the tops of `spans` and back along their bottoms.
fn polygon(spans: &[(f32, f32, f32)], color: Color) -> Primitive {
    let mut points = Vec::with_capacity(spans.len() * 2 + 2);
    if let [(x, top, bottom)] = spans {
        // A lone column still needs width to fill.
        points.extend([[x - 0.5, *top], [x + 0.5, *top], [x + 0.5, *bottom], [x - 0.5, *bottom]]);
    } else {
        points.extend(spans.iter().map(|(x, top, _)| [*x, *top]));
        points.extend(spans.iter().rev().map(|(x, _, bottom)| [*x, *bottom]));
    }
    Primitive::Fill { points, color }
}

fn steps(points: &[[f32; 2]]) -> Vec<[f32; 2]> {
    points.iter().take(1).copied().chain(points.windows(2).flat_map(|p| [[p[1][0], p[0][1]], p[1]])).collect()
}
