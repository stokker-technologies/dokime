// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;

pub(super) fn histogram(p: &Histogram, f: Frame<'_>) -> Scene {
    let hidden = f.viewport.hidden;
    let bins = || p.series.iter().enumerate().filter(|(i, _)| !hidden.contains(*i)).flat_map(|(i, t)| t.bins.iter().map(move |b| (i, b)));
    let x = Range::of(bins().flat_map(|(_, b)| [project(b.lower, p.axes.log_x), project(b.upper, p.axes.log_x)]));
    let y = Range::of(bins().map(|(_, b)| project(b.count as f64, p.axes.log_y)).chain([0.]));
    let h = Header {
        title: p.title.clone(),
        entries: entries(p.series.iter().map(|t| &t.label), f.theme),
        left_label: "Count".into(),
        right_label: String::new(),
    };
    let (x, y) = (x.map(|v| v.padded(0.)), y.map(|v| Range { min: 0., max: v.max.max(1.) * 1.04 }));
    f.viewport.fit(x, y);
    let (mut scene, m) = cartesian(&f, h, &p.axes, &p.x_label, &[], f.viewport.x, f.viewport.y);
    let mut readings = Vec::new();
    for (i, t) in p.series.iter().enumerate().filter(|(i, _)| !hidden.contains(*i)) {
        for (n, b) in t.bins.iter().enumerate() {
            let mut left = m.sx(project(b.lower, p.axes.log_x));
            let mut right = m.sx(project(b.upper, p.axes.log_x));
            if b.lower == b.upper {
                let half = (m.area.w * 0.15).min(48.);
                left -= half;
                right += half;
            }
            let top = m.sy(project(b.count as f64, p.axes.log_y));
            if !left.is_finite() || !top.is_finite() || right < m.area.x || left > m.area.right() {
                continue;
            }
            let rect = Rect {
                x: left,
                y: top,
                w: (right - left - 1.).max(1.),
                h: if p.axes.log_y { m.area.bottom() } else { m.sy(0.) } - top,
            };
            let hit = f.hover.is_some_and(|point| m.area.contains(point) && point[0] >= left && point[0] < right);
            if rect.h > 0. {
                scene.data.push(Primitive::Rect {
                    rect,
                    color: f.theme.trace(i).with_alpha(if hit { 1. } else { 0.8 }),
                });
            }
            if hit {
                let prefix = if p.series.len() > 1 { format!("{} · ", p.series[i].label) } else { String::new() };
                let label = p.labels.get(i).and_then(|labels| labels.get(n)).cloned().unwrap_or_else(|| {
                    let edge = |v| ticks::readout(v, b.upper - b.lower, AxisKind::Value);
                    format!("{} – {}", edge(b.lower), edge(b.upper))
                });
                readings.push(format!("{prefix}{label}: {}", b.count));
            }
        }
    }
    if let Some(cursor) = f.hover
        && !readings.is_empty()
    {
        tooltip(&readings, cursor, m.area, f.theme, &mut scene.over);
    }
    guides(&mut scene, m, &p.axes, f.hover, f.theme);
    scene
}

pub(super) fn boxes(p: &BoxPlot, f: Frame<'_>) -> Scene {
    let visible = || p.series.iter().enumerate().filter(|(i, _)| !f.viewport.hidden.contains(*i));
    let labels: Vec<_> = visible().map(|(_, b)| b.label.clone()).collect();
    let range = Range::of(
        visible()
            .flat_map(|(_, b)| [b.lower, b.q1, b.median, b.q3, b.upper].into_iter().chain(b.outliers.iter().copied()))
            .map(|v| project(v, p.axes.log_y)),
    );
    let h = Header {
        title: p.title.clone(),
        entries: entries(p.series.iter().map(|t| &t.label), f.theme),
        left_label: unit(&p.y_label, &p.axes.y_unit),
        right_label: String::new(),
    };
    let (mut scene, m) = cartesian(
        &f,
        h,
        &p.axes,
        "",
        &labels,
        Range { min: 0., max: labels.len().max(1) as f64 },
        range.unwrap_or(Range::UNIT).padded(0.05),
    );
    for (n, (i, b)) in visible().enumerate() {
        let x = m.sx(n as f64 + 0.5);
        let w = (m.area.w / m.x.span() as f32 * 0.28).min(48.);
        let y = |v| m.sy(project(v, p.axes.log_y));
        let color = f.theme.trace(i);
        let [lo, q1, mid, q3, hi] = [b.lower, b.q1, b.median, b.q3, b.upper].map(y);
        if ![lo, q1, mid, q3, hi].iter().all(|v| v.is_finite()) {
            continue;
        }
        for (l, r) in [
            ([x, lo], [x, q1]),
            ([x, hi], [x, q3]),
            ([x - w, mid], [x + w, mid]),
            ([x - w / 2., lo], [x + w / 2., lo]),
            ([x - w / 2., hi], [x + w / 2., hi]),
        ] {
            scene.data.push(Primitive::Line {
                points: vec![l, r],
                color,
                width: LINE_WIDTH,
            });
        }
        scene.data.push(Primitive::Rect {
            rect: Rect { x: x - w, y: q3, w: 2. * w, h: q1 - q3 },
            color: color.with_alpha(0.45),
        });
        for &v in b.outliers.iter().filter(|v| y(**v).is_finite()) {
            scene.data.push(Primitive::Dot { center: [x, y(v)], radius: 2., color });
        }
        if let Some(cursor) = f.hover.filter(|p| m.area.contains(*p) && (p[0] - x).abs() < w) {
            tooltip(
                &[
                    b.label.clone(),
                    format!("Median {}", ticks::number(b.median)),
                    format!("Quartiles {} – {}", ticks::number(b.q1), ticks::number(b.q3)),
                    format!("Whiskers {} – {}", ticks::number(b.lower), ticks::number(b.upper)),
                ],
                cursor,
                m.area,
                f.theme,
                &mut scene.over,
            );
        }
    }
    guides(&mut scene, m, &p.axes, f.hover, f.theme);
    scene
}
