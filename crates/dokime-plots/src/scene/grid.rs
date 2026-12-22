// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
// === Contour === //

pub(super) fn contour(plot: &Contour, frame: Frame<'_>) -> Scene {
    let Frame {
        viewport,
        size,
        scale,
        theme,
        hover,
        lag,
        cache,
        ..
    } = frame;
    let grid = &Grid {
        x: cache.project(&plot.grid.x, plot.axes.log_x),
        y: cache.project(&plot.grid.y, plot.axes.log_y),
        z: cache.project(&plot.grid.z, false),
    };
    let mut scene = Scene::default();
    viewport.track_x(ends(&grid.x));
    viewport.fit(ends(&grid.x), ends(&grid.y));
    let z = cache.extent(&grid.z).unwrap_or(Range::UNIT);
    let (top, footer) = layout(
        &Header {
            title: plot.title.clone(),
            entries: Vec::new(),
            left_label: unit(&plot.y_label, &plot.axes.y_unit),
            right_label: plot.z_label.clone(),
        },
        size,
        48.,
        theme,
        &mut scene,
        viewport,
    );
    let mut over = std::mem::take(&mut scene.over);
    let top = top + marker_height(&plot.axes);
    let estimate = area(size, top, 48.0, 0.0, ROW * 2.0 + 4.0 + footer);
    let y_ticks = ticks::ticks(viewport.y, (estimate.h / 40.0).max(2.0) as usize, vertical_kind(&plot.axes));
    let z_ticks = ticks::ticks(z, (estimate.h / 40.0).max(2.0) as usize, AxisKind::Value);
    let area = area(size, top, gutter(&y_ticks) + 6.0, PAD + COLOR_BAR + 4.0 + gutter(&z_ticks), ROW * 2.0 + 4.0 + footer);
    let mapping = Mapping { area, x: viewport.x, y: viewport.y };
    let x_ticks = ticks::x_ticks(viewport.x, (area.w / 90.0).max(2.0) as usize, kind(plot.axes.log_x), plot.axes.time_origin);

    let (width, height) = ((area.w * scale).ceil() as u32, (area.h * scale).ceil() as u32);
    let key = hash((
        grid.x.as_ptr(),
        grid.y.as_ptr(),
        grid.z.as_ptr(),
        grid.z.len(),
        range_bits(viewport.x),
        range_bits(viewport.y),
        width,
        height,
        plot.scale,
        plot.levels,
    ));
    let shading = Shading {
        range: z,
        scale: plot.scale,
        levels: plot.levels,
    };
    let image = cache.raster(key, || raster::contour(grid, viewport.x, viewport.y, shading, width, height));
    let data = vec![Primitive::Image { rect: area, raster: image }];
    // Grid lines go over the fill, which would hide them.
    over.push(grid_lines(&mapping, &x_ticks, &y_ticks, theme));
    tick_labels(&y_ticks, |value| [area.x - 6.0, mapping.sy(value)], Align::End, Align::Center, theme, &mut over);
    x_labels(&x_ticks, &mapping, theme, &mut over);
    crosshair(area, hover, theme, &mut over);
    over.push(text(
        [area.x + area.w / 2.0, area.bottom() + ROW + 4.0],
        &x_title(&plot.x_label, &plot.axes),
        FONT,
        theme.muted,
        Align::Center,
        Align::Start,
    ));
    color_bar(shading, area, scale, cache, theme, &mut over);
    if let Some(cursor) = hover.filter(|point| area.contains(*point)) {
        let (x, y) = (mapping.data_x(cursor[0]), mapping.data_y(cursor[1]));
        if let Some(value) = raster::sample(grid, x, y) {
            let lines = [
                format!(
                    "{} {}",
                    plot.x_label,
                    ticks::cursor(x, viewport.x.span(), kind(plot.axes.log_x), plot.axes.time_origin, &x_ticks, cache.local_time)
                ),
                format!("{} {}", plot.y_label, ticks::cursor(y, viewport.y.span(), vertical_kind(&plot.axes), None, &y_ticks, None)),
                format!("{} {}", plot.z_label, ticks::reading(value, z.span(), AxisKind::Value, &z_ticks)),
            ];
            tooltip(&lines, cursor, area, theme, &mut over);
        }
    }
    lag_notice(lag, area, theme, &mut over);

    scene.area = area;
    scene.over = over;
    scene.data = data;
    guides(&mut scene, mapping, &plot.axes, hover, theme);
    scene
}

pub(super) fn chart(p: &GridChart, f: Frame<'_>) -> Scene {
    let Some(frame) = p.frames.get(p.selected) else { return Scene::default() };
    let rows: Vec<_> = p
        .rows
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let start = i * p.columns.len();
            (label, frame.values.get(start..start + p.columns.len()).unwrap_or_default())
        })
        .collect();
    let h = Header {
        title: p.title.clone(),
        entries: Vec::new(),
        left_label: match &frame.label {
            GridLabel::Text(label) => label.clone(),
            GridLabel::Local(ms) => f.cache.local_time.map(|format| format(*ms, false)).unwrap_or_default(),
        },
        right_label: String::new(),
    };
    matrix(f, h, &rows, &p.columns, p.scale, &frame.highlights)
}

pub(super) fn strip(p: &HeatStrip, f: Frame<'_>) -> Scene {
    let rows: Vec<_> =
        p.series.iter().enumerate().filter(|(i, _)| !f.viewport.hidden.contains(*i)).map(|(_, s)| (&s.label, s.values.as_ref())).collect();
    let h = Header {
        title: p.title.clone(),
        entries: entries(p.series.iter().map(|s| &s.label), f.theme),
        left_label: String::new(),
        right_label: String::new(),
    };
    matrix(f, h, &rows, &p.categories, p.scale, &[])
}

fn ink(fill: Color) -> Color {
    let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let luminance = 0.2126 * linear(fill.r) + 0.7152 * linear(fill.g) + 0.0722 * linear(fill.b);
    if luminance > 0.179 { Color::hex(0) } else { Color::hex(0xffffff) }
}

/// Space between a row label and its first cell.
const LABEL_GAP: f32 = 12.;

fn matrix(
    f: Frame<'_>, h: Header, rows: &[(&String, &[f64])], cols: &[String], scale: crate::ColorScale, highlights: &[Highlight],
) -> Scene {
    let mut scene = Scene::default();
    let gutter = rows.iter().map(|(label, _)| text_width(label, FONT)).fold(0., f32::max);
    // Row labels keep a clear gap before the first cell.
    let (top, footer) = layout(&h, f.size, gutter + LABEL_GAP, f.theme, &mut scene, f.viewport);
    let a = area(f.size, top, gutter + LABEL_GAP, PAD, ROW + 4. + footer);
    scene.area = a;
    let w = a.w / cols.len().max(1) as f32;
    let height = a.h / rows.len().max(1) as f32;
    let bounds = Range::of(rows.iter().flat_map(|(_, values)| values.iter().copied())).unwrap_or(Range::UNIT).padded(0.);
    for (i, col) in cols.iter().enumerate().step_by((48. / w).ceil() as usize) {
        scene.over.push(text([a.x + (i as f32 + 0.5) * w, a.bottom() + 4.], col, FONT, f.theme.muted, Align::Center, Align::Start));
    }
    for (j, (row, values)) in rows.iter().enumerate() {
        let y = a.y + j as f32 * height;
        scene.over.push(text([a.x - LABEL_GAP + 2., y + height / 2.], row, FONT, f.theme.muted, Align::End, Align::Center));
        for (i, (col, &v)) in cols.iter().zip(*values).enumerate() {
            let x = a.x + i as f32 * w;
            let r = Rect {
                x,
                y,
                w: (w - 1.).max(1.),
                h: (height - 1.).max(1.),
            };
            if v.is_finite() {
                let fill = scale.at(bounds.fraction(v));
                cell(&mut scene, &f, r, fill, || format!("{row} · {col} · {}", ticks::number(v)));
                if w > 48. && height > 20. {
                    scene.data.push(text(
                        [x + w / 2., y + height / 2.],
                        &ticks::readout(v, bounds.span(), AxisKind::Value),
                        FONT,
                        ink(fill),
                        Align::Center,
                        Align::Center,
                    ));
                }
            }
        }
    }
    for highlight in highlights {
        let Some((_, values)) = rows.get(highlight.row) else { continue };
        let Some(&v) = values.get(highlight.column) else { continue };
        let color = if v.is_finite() { ink(scale.at(bounds.fraction(v))) } else { f.theme.foreground };
        let x = a.x + highlight.column as f32 * w;
        let y = a.y + highlight.row as f32 * height;
        scene.data.push(Primitive::Line {
            points: vec![[x, y], [x + w, y], [x + w, y + height], [x, y + height], [x, y]],
            color,
            width: 3.,
        });
        scene.data.push(text([x + 3., y + 3.], &highlight.label, FONT, color, Align::Start, Align::Start));
    }
    scene
}
