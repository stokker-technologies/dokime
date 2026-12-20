// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;

fn stack(totals: &mut [f64; 2], v: f64) -> (f64, f64) {
    let sum = &mut totals[usize::from(v < 0.)];
    let start = *sum;
    *sum += v;
    (start, *sum)
}
fn order(totals: &[f64], pareto: bool) -> Vec<usize> {
    let mut indices: Vec<_> = (0..totals.len()).collect();
    if pareto {
        indices.sort_by(|&i, &j| totals[j].total_cmp(&totals[i]));
    }
    indices
}
pub(super) fn bar(p: &Bar, f: Frame<'_>) -> Scene {
    let visible: Vec<_> = p.series.iter().enumerate().filter(|(i, _)| !f.viewport.hidden.contains(*i)).collect();
    let pareto = p.arrangement == Arrangement::Pareto;
    let grouped = p.arrangement == Arrangement::Grouped;
    let mut bounds = Vec::new();
    let mut bars = Vec::new();
    let mut totals = Vec::new();
    for i in 0..p.categories.len() {
        let mut sums = [0.; 2];
        let mut row = Vec::new();
        for (slot, &(key, t)) in visible.iter().enumerate() {
            let Some(&v) = t.values.get(i).filter(|v| v.is_finite()) else {
                continue;
            };
            let (a, b) = stack(&mut sums, v);
            let (a, b) = if grouped { (0., v) } else { (a, b) };
            bounds.extend([project(a, p.axes.log_y), project(b, p.axes.log_y)]);
            row.push((slot, key, a, b, v));
        }
        totals.push(sums[0]);
        bars.push(row);
    }
    let indices = order(&totals, pareto);
    let labels: Vec<_> = indices.iter().map(|&i| p.categories[i].clone()).collect();
    let h = Header {
        title: p.title.clone(),
        entries: entries(p.series.iter().map(|s| &s.label), f.theme),
        left_label: unit(&p.y_label, &p.axes.y_unit),
        right_label: if pareto { unit("Cumulative", "%") } else { String::new() },
    };
    let (mut scene, m) = cartesian(
        &f,
        h,
        &p.axes,
        "",
        &labels,
        Range { min: 0., max: labels.len().max(1) as f64 },
        Range::of(bounds).unwrap_or(Range::UNIT).padded(0.05),
    );
    let maximum = totals.iter().copied().fold(0., f64::max).max(f64::MIN_POSITIVE);
    let total = totals.iter().map(|v| v / maximum).sum::<f64>();
    let mut sum = 0.;
    let mut points = Vec::new();
    for (n, i) in indices.into_iter().enumerate() {
        let width = 0.8 / if grouped { visible.len().max(1) as f64 } else { 1. };
        for &(slot, key, a, b, v) in &bars[i] {
            let left = n as f64 + 0.1 + if grouped { slot as f64 * width } else { 0. };
            let (a, b) = (project(a, p.axes.log_y), project(b, p.axes.log_y));
            if !b.is_finite() {
                continue;
            }
            let top = m.sy(b);
            let base = if a.is_finite() { m.sy(a) } else { m.area.bottom() };
            let rect = Rect {
                x: m.sx(left),
                y: top.min(base),
                w: m.sx(left + width) - m.sx(left),
                h: (base - top).abs(),
            };
            cell(&mut scene, &f, rect, f.theme.trace(key), || format!("{} · {} {}", labels[n], p.series[key].label, ticks::number(v)));
        }
        if pareto && total > 0. {
            sum += totals[i] / maximum;
            points.push([m.sx(n as f64 + 0.5), m.area.bottom() - m.area.h * (sum / total) as f32]);
        }
    }
    if !points.is_empty() {
        for percent in [0, 25, 50, 75, 100] {
            let y = m.area.bottom() - m.area.h * percent as f32 / 100.;
            scene.over.push(text([m.area.right() + 6., y], &percent.to_string(), FONT, f.theme.muted, Align::Start, Align::Center));
        }
        for &center in &points {
            scene.over.push(Primitive::Dot {
                center,
                radius: 3.,
                color: f.theme.foreground,
            });
        }
        scene.data.push(Primitive::Line {
            points,
            color: f.theme.foreground,
            width: LINE_WIDTH,
        });
    }
    guides(&mut scene, m, &p.axes, f.hover, f.theme);
    scene
}

#[test]
fn signs_stack_independently() {
    let mut sums = [0.; 2];
    assert_eq!(stack(&mut sums, 4.), (0., 4.));
    assert_eq!(stack(&mut sums, -2.), (0., -2.));
    assert_eq!(stack(&mut sums, 3.), (4., 7.));
}
#[test]
fn pareto_keeps_ties_in_source_order() {
    assert_eq!(order(&[2., 5., 2., 3.], true), [1, 3, 0, 2]);
}
