// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! A window of plots over built-in datasets, for trying the renderer and measuring it.
//!
//! `plots-sandbox [dataset]` opens the window. `plots-sandbox --measure <dataset> [seconds]`
//! pans the dataset's first plot on every frame for the given time (10 s by default), then
//! prints frame timings as JSON and exits. On Windows, `--shot <dataset> <file.png>` saves the client area.

mod datasets;

use std::time::{Duration, Instant};

use dokime_desktop::plots::PlotView;
use dokime_plots::Theme;
use gpui_kit::{
    App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowBounds, WindowOptions, div, px, rgb, size,
};

use datasets::{Dataset, Kind, Live};

/// How long a measurement warms up before it counts frames.
const WARM_UP: Duration = Duration::from_secs(1);

/// The sandbox window: datasets on the left, their plots on the right.
struct Sandbox {
    kind: Kind,
    views: Vec<Entity<PlotView>>,
    live: Option<Live>,
    measure: Option<Measure>,
    points: usize,
    shot: Option<String>,
}

/// A running measurement.
struct Measure {
    started: Instant,
    length: Duration,
    frames: u64,
    cleared: bool,
}

impl Sandbox {
    fn new(kind: Kind, measure: Option<Duration>, shot: Option<String>, cx: &mut Context<Self>) -> Sandbox {
        // Live datasets revise their plots ten times a second, as the host's live frames do.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let Ok(live) = this.update(cx, |this, _| this.live.take()) else { break };
                let Some(mut live) = live else { continue };
                let (live, (plots, behind)) = cx
                    .background_executor()
                    .spawn(async move {
                        let tick = live.tick();
                        (live, tick)
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if this.live.is_none() && matches!(this.kind, Kind::Lorenz | Kind::Telemetry) {
                            this.live = Some(live);
                            this.tick(plots, behind, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut sandbox = Sandbox {
            kind,
            views: Vec::new(),
            live: None,
            measure: None,
            points: 0,
            shot,
        };
        sandbox.open(kind, cx);
        if sandbox.shot.is_some() {
            sandbox.live = None;
        }
        sandbox.measure = measure.map(|length| Measure {
            started: Instant::now(),
            length,
            frames: 0,
            cleared: false,
        });
        sandbox
    }

    fn open(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let started = Instant::now();
        let Dataset { plots, live } = datasets::load(kind);
        eprintln!("{}: generated in {:?}", kind.id(), started.elapsed());
        self.points = plots.iter().map(|(plot, _)| plot.point_count()).sum();
        self.views = plots.into_iter().map(|(plot, viewport)| cx.new(|_| PlotView::new(plot, viewport, Theme::dark()))).collect();
        self.live = live;
        self.kind = kind;
        cx.notify();
    }

    fn tick(&mut self, plots: Vec<dokime_plots::Plot>, behind: Option<Duration>, cx: &mut Context<Self>) {
        self.points = plots.iter().map(|plot| plot.point_count()).sum();
        for (view, plot) in self.views.iter().zip(plots) {
            view.update(cx, |view, cx| {
                view.set_plot(plot, cx);
                view.set_behind(behind, cx);
            });
        }
    }

    /// Advances a measurement by one frame: pans the first plot back and forth and finishes on time.
    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(measure) = &mut self.measure else { return };
        let Some(first) = self.views.first().cloned() else { return };
        let elapsed = measure.started.elapsed();
        if !measure.cleared && elapsed >= WARM_UP {
            measure.cleared = true;
            measure.frames = 0;
            first.update(cx, |view, _| view.clear_stats());
        }
        if elapsed >= WARM_UP + measure.length {
            self.measure = None;
            report(self.kind, self.points, &first, cx);
            cx.quit();
            return;
        }
        measure.frames += 1;
        let direction = if (measure.frames / 120) % 2 == 0 { 1.0 } else { -1.0 };
        first.update(cx, |view, cx| view.pan(0.004 * direction, 0.0, cx));
        window.request_animation_frame();
    }
}

/// Prints the first plot's frame timings as one JSON line.
fn report(kind: Kind, points: usize, view: &Entity<PlotView>, cx: &App) {
    let stats = view.read(cx).stats();
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    let interval = stats.interval.quantile(0.5);
    println!(
        "{{\"dataset\":\"{}\",\"points\":{},\"frames\":{},\"fps_median\":{:.1},\"interval_p95_ms\":{:.2},\"build_p50_ms\":{:.2},\"build_p95_ms\":{:.2},\"paint_p50_ms\":{:.2},\"paint_p95_ms\":{:.2}}}",
        kind.id(),
        points,
        stats.interval.len(),
        if interval.is_zero() { 0.0 } else { 1.0 / interval.as_secs_f64() },
        ms(stats.interval.quantile(0.95)),
        ms(stats.build.quantile(0.5)),
        ms(stats.build.quantile(0.95)),
        ms(stats.paint.quantile(0.5)),
        ms(stats.paint.quantile(0.95)),
    );
}

impl Render for Sandbox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.step(window, cx);
        if let Some(path) = self.shot.take() {
            // Run PrintWindow off the UI thread so the window can answer the paint request.
            window.on_next_frame(move |_, cx| {
                let capture = cx.background_executor().spawn(async move {
                    dokime_runtime::process::command("powershell.exe")
                        .args(["-NoProfile", "-NonInteractive", "-Command", include_str!("shot.ps1")])
                        .env("PLOT_PID", std::process::id().to_string())
                        .env("PLOT_SHOT", path)
                        .status()
                });
                cx.spawn(async move |cx| {
                    if !capture.await.is_ok_and(|s| s.success()) {
                        eprintln!("Could not capture the sandbox window");
                        std::process::exit(1);
                    }
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
        }
        let sidebar = div().w(px(220.0)).h_full().flex().flex_col().gap_1().p_3().bg(rgb(0x0f1114)).children(datasets::ALL.map(|kind| {
            let selected = kind == self.kind;
            div()
                .id(SharedString::from(kind.id()))
                .px_3()
                .py_2()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .text_color(rgb(if selected { 0xe6e8eb } else { 0x8b929a }))
                .when_selected(selected)
                .hover(|style| style.bg(rgb(0x1d2126)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.measure.is_none() {
                        this.open(kind, cx);
                    }
                }))
                .child(kind.title())
        }));
        let stats = self.views.first().map(|view| {
            let stats = view.read(cx).stats();
            format!(
                "{} points · layout p95 {:.1} [ms] · paint p95 {:.1} [ms]",
                self.points,
                stats.build.quantile(0.95).as_secs_f64() * 1000.0,
                stats.paint.quantile(0.95).as_secs_f64() * 1000.0
            )
        });
        let rows = self.views.chunks(2).map(|row| {
            div()
                .flex_1()
                .flex()
                .gap_3()
                .children(row.iter().map(|view| div().flex_1().h_full().rounded_lg().overflow_hidden().child(view.clone())))
        });
        let main = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(div().text_xl().text_color(rgb(0xe6e8eb)).child(self.kind.title()))
            .child(div().text_sm().text_color(rgb(0x8b929a)).child(self.kind.subtitle()))
            .child(div().flex_1().flex().flex_col().gap_3().children(rows))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_xs()
                    .text_color(rgb(0x8b929a))
                    .child("Drag to zoom · Shift-drag to pan · click for wheel zoom · double-click to fit")
                    .child(stats.unwrap_or_default()),
            );
        div().size_full().flex().bg(rgb(0x15181c)).child(sidebar).child(main)
    }
}

/// Highlights the selected dataset in the sidebar.
trait Selected {
    fn when_selected(self, selected: bool) -> Self;
}

impl<E: Styled> Selected for E {
    fn when_selected(self, selected: bool) -> Self {
        if selected { self.bg(rgb(0x262b31)) } else { self }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mut shot = None;
    let (kind, measure) = match arguments.as_slice() {
        [flag, dataset, path] if flag == "--shot" && cfg!(windows) && Kind::from_id(dataset).is_some() => {
            shot = Some(path.clone());
            (Kind::from_id(dataset).unwrap_or(Kind::Telemetry), None)
        }
        [flag, dataset, rest @ ..] if flag == "--measure" => {
            let Some(kind) = Kind::from_id(dataset) else {
                eprintln!("unknown dataset {dataset}; choose one of: {}", datasets::ALL.map(Kind::id).join(", "));
                std::process::exit(2);
            };
            let seconds = rest.first().and_then(|value| value.parse().ok()).unwrap_or(10.0);
            (kind, Some(Duration::from_secs_f64(seconds)))
        }
        [] => (Kind::Telemetry, None),
        [dataset] if Kind::from_id(dataset).is_some() => (Kind::from_id(dataset).unwrap_or(Kind::Telemetry), None),
        _ => {
            eprintln!("usage: plots-sandbox [<dataset> | --measure <dataset> [seconds] | --shot <dataset> <file.png>]");
            std::process::exit(2);
        }
    };
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Dark, None, cx);
        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        if measure.is_some() {
            // Measure frame delivery without GPUI's inactive-window 30 Hz cap.
            options.inactive_frame_interval = None;
            options.focus = false;
        }
        gpui_kit::open_window(options, cx, move |_, cx| cx.new(|cx| Sandbox::new(kind, measure, shot, cx))).detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
