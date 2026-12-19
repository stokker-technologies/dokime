// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use dokime_desktop::plots::PlotView;
use dokime_plots::{
    Theme, TimeSeries,
    view::{Mode, Viewport},
};
use dokime_presentation::plots::project;
use dokime_protocol::{
    host::plots::*,
    model::{Plot, PlotKind},
};
use gpui_kit::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, base::Root, div, px, size,
    test::TestWindowExt,
};
use prost::Message;
use std::time::Instant;

struct Grid {
    plots: Vec<Entity<PlotView>>,
    offset: usize,
}

impl Render for Grid {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut grid = div().size_full().relative().overflow_hidden();
        for (i, view) in self.plots.iter().enumerate() {
            let top = (i / 3 * 240) as f32 - self.offset as f32;
            if top < 900. && top > -240. {
                grid = grid.child(div().absolute().top(px(top)).left(px((i % 3 * 480) as f32)).w(px(480.)).h(px(240.)).child(view.clone()));
            }
        }
        grid
    }
}

fn source(start: usize, bounded: bool) -> Vec<u8> {
    let samples: Vec<_> = (start..start + 5000)
        .map(|n| {
            let t = n as f64 / 1000.;
            (t, (t * 314.).sin())
        })
        .collect();
    // Model the host's first, low, high and last samples for each visible column.
    let points = if bounded {
        let mut out = Vec::with_capacity(480 * 4);
        for i in 0..480 {
            let bucket = &samples[i * 5000 / 480..(i + 1) * 5000 / 480];
            let mut picks = [
                bucket[0],
                *bucket.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap(),
                *bucket.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap(),
                bucket[bucket.len() - 1],
            ];
            picks.sort_by(|a, b| a.0.total_cmp(&b.0));
            out.extend(picks);
        }
        out
    } else {
        samples
    };
    let (time, y) = points.into_iter().map(|(t, v)| (t, NullableNumber { value: Some(v) })).unzip();
    let frame = PlotFrame {
        mode: Some(PlotCartesianMode::Aligned as i32),
        time,
        series: vec![PlotColumn { y, ..Default::default() }],
        ..Default::default()
    };
    PlotEnvelope {
        payload: Some(PlotPayload {
            frame: Some(frame),
            series: vec![PlotSeries::default()],
            ..Default::default()
        }),
        ..Default::default()
    }
    .encode_to_vec()
}

#[gpui_kit::test]
#[ignore = "Release frame benchmark"]
fn frames(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let theme = Theme::light();
    let grid = cx.new(|cx| Grid {
        plots: (0..48).map(|_| cx.new(|_| PlotView::new(TimeSeries::default().into(), Viewport::new(Mode::Fit), theme.clone()))).collect(),
        offset: 0,
    });
    let window = cx.open_window(size(px(1440.), px(900.)), |w, cx| Root::new(grid.clone(), w, cx));
    let descriptor = Plot {
        kind: PlotKind::TimeSeries as i32,
        ..Default::default()
    };
    for bounded in [false, true] {
        for age in [0, 36_000_000] {
            for scrolling in [false, true] {
                let mut samples = vec![];
                for frame in 0..130 {
                    let data = source(age + frame * 1000 / 60, bounded);
                    let start = Instant::now();
                    grid.update(cx, |g, cx| {
                        g.offset = if scrolling { frame * 9 } else { 0 };
                        for view in &g.plots[g.offset / 240 * 3..(g.offset + 900).div_ceil(240) * 3] {
                            let plot =
                                project(&descriptor, &PlotEnvelope::decode(data.as_slice()).unwrap(), None, None, &theme, |_, _| None)
                                    .unwrap();
                            view.update(cx, |v, cx| v.set_plot(plot, cx));
                        }
                        cx.notify();
                    });
                    let decode = start.elapsed();
                    cx.update_window(window.into(), |_, w, cx| {
                        w.simulate_next_frame(cx);
                        w.render_frame(cx)
                    })
                    .unwrap();
                    cx.run_until_parked();
                    let total = start.elapsed();
                    if frame >= 10 {
                        samples.push((total.as_secs_f64() * 1000., decode.as_secs_f64() * 1000.));
                    }
                }
                samples.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mean = samples.iter().map(|p| p.0).sum::<f64>() / 120.;
                let decode = samples.iter().map(|p| p.1).sum::<f64>() / 120.;
                let (mut build, mut paint) = (0, 0);
                grid.read_with(cx, |g, cx| {
                    for v in &g.plots[g.offset / 240 * 3..(g.offset + 900).div_ceil(240) * 3] {
                        let stats = v.read(cx).stats();
                        build += stats.build.quantile(0.5).as_micros();
                        paint += stats.paint.quantile(0.5).as_micros();
                    }
                });
                eprintln!(
                    "bounded={bounded} age={age} scroll={scrolling} mean={mean:.2}ms p95={:.2}ms rate={:.1}fps decode+project={decode:.2}ms medians build={build}us paint={paint}us",
                    samples[113].0,
                    1000. / mean
                );
            }
        }
    }
}
