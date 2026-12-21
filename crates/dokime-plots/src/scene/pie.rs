// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;

pub(super) fn pie(p: &Pie, f: Frame<'_>) -> Scene {
    let mut scene = Scene::default();
    let mut h = Header {
        title: p.title.clone(),
        entries: entries(p.slices.iter().map(|s| &s.label), f.theme),
        left_label: String::new(),
        right_label: String::new(),
    };
    for (entry, slice) in h.entries.iter_mut().zip(&p.slices) {
        entry.value = Some(ticks::number(slice.value));
    }
    let (top, footer) = layout(&h, f.size, 0., f.theme, &mut scene, f.viewport);
    let a = area(f.size, top, 0., 0., footer);
    scene.area = a;
    let slices = || p.slices.iter().enumerate().filter(|(i, s)| !f.viewport.hidden.contains(*i) && s.value.is_finite() && s.value > 0.);
    let max = slices().map(|(_, s)| s.value).fold(0., f64::max);
    let total = slices().map(|(_, s)| s.value / max).sum::<f64>();
    let (x, y, r) = (a.x + a.w / 2., a.y + a.h / 2., a.w.min(a.h) / 2.);
    let inner = r * p.hole.clamp(0., 1.);
    let mut start = 0.;
    for (i, s) in slices() {
        let fraction = s.value / max / total;
        let end = start + fraction as f32 * std::f32::consts::TAU;
        let count = ((end - start) * r / 3.).ceil().max(1.) as usize;
        let point = |k: usize, r: f32| {
            let angle = start + (end - start) * k as f32 / count as f32;
            [x + r * angle.sin(), y - r * angle.cos()]
        };
        let points = (0..=count).map(|k| point(k, r)).chain((0..=count).rev().map(|k| point(k, inner))).collect();
        scene.data.push(Primitive::Fill { points, color: f.theme.trace(i) });
        if let Some(cursor) = f.hover {
            let (dx, dy) = (cursor[0] - x, cursor[1] - y);
            let theta = dx.atan2(-dy).rem_euclid(std::f32::consts::TAU);
            if (inner..=r).contains(&dx.hypot(dy)) && (start..end).contains(&theta) {
                tooltip(
                    &[s.label.clone(), format!("{} ({:.1}%)", ticks::number(s.value), fraction * 100.)],
                    cursor,
                    a,
                    f.theme,
                    &mut scene.over,
                );
            }
        }
        start = end;
    }
    scene
}
