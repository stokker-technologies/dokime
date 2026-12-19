// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::PlotView;
use crate::{
    client,
    connection::host,
    document::{Document, context},
};
use dokime_client_internal::{DocumentPlotDefinition, PlotRequest, PlotWindow, PlotsSnapshotsWatchOptions};
use dokime_plots::{
    color::Theme,
    model::Plot,
    view::{Mode, Viewport},
};
use dokime_presentation::plots::{self, live::LivePlot};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{ActiveTheme, Sizable, ThemeMode, WindowExt, button::Button, h_flex, v_flex},
    *,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tonic::Status;

type Selection = BTreeMap<String, DocumentPlotDefinition>;
#[derive(Default)]
pub(crate) struct Panels {
    active: Selection,
    pub(crate) prompts: Vec<dokime_client_internal::PromptView>,
    shown: Vec<dokime_client_internal::PromptView>,
    next: Rc<RefCell<Selection>>,
    views: HashMap<String, Entity<PlotView>>,
    labels: HashMap<String, String>,
    stats: HashMap<String, Entity<Statistics>>,
    settings: HashMap<String, Settings>,
    watch: Option<(Task<()>, Task<()>)>,
    error: Option<String>,
}

struct Frame {
    id: String,
    plot: Option<Plot>,
    label: Option<String>,
    stats: Vec<[String; 8]>,
    behind: u64,
}

async fn stream(
    host: host::Session, selection: Selection, prompts: Vec<dokime_client_internal::PromptView>, theme: Theme, tx: mpsc::Sender<Vec<Frame>>,
) -> Result<(), Status> {
    let requests = selection.values().filter_map(|def| def.request.clone()).collect();
    let mut watch = host
        .client()
        .plots
        .snapshots
        .watch_with(
            requests,
            PlotsSnapshotsWatchOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    let mut held = HashMap::<String, LivePlot>::new();
    let start = Instant::now();
    while let Some(update) = watch.next().await? {
        if update.resync_required.is_some() {
            return Err(Status::aborted("Plot Data Changed"));
        }
        let mut frames = Vec::new();
        let now = start.elapsed().as_millis() as u64;
        for change in update.updates {
            let Some(id) = change.envelope.as_ref().map(|e| e.plot_id.clone()) else { continue };
            let Some(descriptor) = selection.get(&id).and_then(plots::descriptor) else { continue };
            let live = held.entry(id.clone()).or_default();
            let before = live.data_revision();
            live.apply(change, now).map_err(Status::data_loss)?;
            let changed = live.data_revision() != before;
            let append_id = live.append_id();
            let mut frame = Frame {
                id,
                plot: None,
                label: live.label(now, false),
                stats: vec![],
                behind: update.behind_ms,
            };
            if let Some(envelope) = live.envelope()
                && let Some(payload) = &envelope.payload
            {
                if let Some((title, reason)) = plots::placeholder(payload) {
                    frame.label = Some(format!("{title} · {reason}"))
                } else {
                    if changed {
                        match plots::project(&descriptor, envelope, append_id, &theme, |_, _| None) {
                            Ok(mut plot) => {
                                if let Plot::TimeSeries(series) = &mut plot {
                                    series.axes.markers.extend(plots::prompt_markers(&prompts, theme.trace(0)));
                                }
                                frame.plot = Some(plot);
                            }
                            Err(e) => frame.label = Some(e),
                        }
                    }
                    frame.stats = plots::statistics(&descriptor, payload)
                        .into_iter()
                        .map(|s| {
                            let [a, b, c, d, e, f, g] = s.cells;
                            [s.label, a, b, c, d, e, f, g]
                        })
                        .collect();
                }
            }
            frames.push(frame);
        }
        if tx.send(frames).await.is_err() {
            return Ok(());
        }
    }
    Ok(())
}

impl Panels {
    #[cfg(test)]
    pub(crate) fn painted(&self, cx: &App) -> bool {
        self.views.values().any(|v| !v.read(cx).stats().paint.is_empty())
    }

    pub(crate) fn begin(&mut self, host: Option<host::Session>, window: &mut Window, cx: &mut Context<Document>) {
        let next = Rc::new(RefCell::new(Selection::new()));
        self.next = next.clone();
        let weak = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            let _ = weak.update(cx, |doc, cx| {
                if Rc::ptr_eq(&doc.panels.next, &next) {
                    doc.panels.sync(host, next.take(), window, cx);
                }
            });
        });
    }

    fn sync(&mut self, host: Option<host::Session>, next: Selection, window: &Window, cx: &mut Context<Document>) {
        if self.active == next && self.prompts == self.shown {
            return;
        }
        self.watch = None;
        self.active = next;
        self.shown.clone_from(&self.prompts);
        self.views.retain(|id, _| self.active.contains_key(id));
        self.stats.retain(|id, _| self.active.contains_key(id));
        self.labels.clear();
        self.error = None;
        cx.notify();
        let Some(host) = host.filter(|_| !self.active.is_empty()) else { return };
        let theme = if cx.theme().mode == ThemeMode::Dark { Theme::dark() } else { Theme::light() };
        let (tx, mut rx) = mpsc::channel(1);
        let worker = client::unary(cx, stream(host, self.active.clone(), self.shown.clone(), theme.clone(), tx), |doc, result, cx| {
            doc.panels.error = result.err().map(|e| format!("Stale · {}", e.message()));
            cx.notify();
        });
        let handle = window.window_handle();
        let delivery = cx.spawn(async move |weak, cx| {
            while let Some(first) = rx.recv().await {
                let (send, mut tick) = tokio::sync::oneshot::channel();
                if handle
                    .update(cx, |_, window, _| {
                        window.on_next_frame(move |_, _| {
                            let _ = send.send(());
                        })
                    })
                    .is_err()
                {
                    break;
                }
                // Merge only projected frames. Every host delta has already reached LivePlot.
                let mut frames = HashMap::new();
                let mut batch = first;
                loop {
                    for mut frame in batch {
                        if let Some(previous) = frames.remove(&frame.id) {
                            let previous: Frame = previous;
                            if frame.plot.is_none() {
                                frame.plot = previous.plot;
                            }
                            if frame.stats.is_empty() {
                                frame.stats = previous.stats;
                            }
                        }
                        frames.insert(frame.id.clone(), frame);
                    }
                    tokio::select! {
                        biased;
                        _=&mut tick => break,
                        next=rx.recv()=>if let Some(next)=next {batch=next;}else{let _=tick.await;break;}
                    }
                }
                if weak
                    .update(cx, |doc, cx| {
                        let panels = &mut doc.panels;
                        let mut changed = false;
                        for frame in frames.into_values() {
                            let id = frame.id;
                            if panels.labels.get(&id) != frame.label.as_ref() {
                                changed = true;
                                panels.labels.remove(&id);
                                if let Some(label) = frame.label {
                                    panels.labels.insert(id.clone(), label);
                                }
                            }
                            if !frame.stats.is_empty() {
                                panels.stats.entry(id.clone()).or_insert_with(|| cx.new(|_| Statistics::default())).update(
                                    cx,
                                    |table, cx| {
                                        table.rows = frame.stats;
                                        cx.notify();
                                    },
                                );
                            }
                            if let Some(view) = panels.views.get(&id) {
                                view.update(cx, |view, cx| view.set_behind(Some(Duration::from_millis(frame.behind)), cx));
                            }
                            if let Some(plot) = frame.plot {
                                if let Some(view) = panels.views.get(&id) {
                                    view.update(cx, |view, cx| {
                                        view.set_plot(plot, cx);
                                    });
                                } else {
                                    let view = cx.new(|_| PlotView::new(plot, Viewport::new(Mode::Fit), theme.clone()));
                                    let mut previous = None;
                                    cx.observe(&view, move |_, view, cx| {
                                        let v = view.read(cx).viewport();
                                        let held = (v.mode == Mode::Held).then_some(v.x);
                                        if previous != held {
                                            previous = held;
                                            cx.notify();
                                        }
                                    })
                                    .detach();
                                    panels.views.insert(id, view);
                                    changed = true;
                                }
                            }
                        }
                        if changed {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.watch = Some((worker, delivery));
    }

    pub(crate) fn panel(
        &self, def: &DocumentPlotDefinition, choices: &std::sync::Arc<[dokime_sdk::DataExpression]>, cx: &mut Context<Document>,
    ) -> Div {
        let Some(id) = def.request.as_ref().and_then(|r| r.plot_id.clone()) else { return div().child("Plot Unavailable") };
        let mut def = def.clone();
        if let Some(settings) = self.settings.get(&id)
            && let Some(request) = &mut def.request
        {
            request.window_s = settings.seconds;
            for y in &settings.added {
                if !request.y_expressions.contains(y) {
                    request.y_expressions.push(y.clone());
                    def.traces.push(dokime_sdk::Trace { y: Some(y.clone()), ..Default::default() });
                }
            }
        }
        if let Some(view) = self.views.get(&id) {
            let viewport = view.read(cx).viewport();
            if let Some(request) = &mut def.request
                && viewport.mode == Mode::Held
            {
                request.viewport = Some(PlotWindow { from: viewport.x.min, to: viewport.x.max });
            }
        }
        let visible = self.active.contains_key(&id);
        let key = id.clone();
        let mut panel = v_flex().relative().h(px(300.)).w_full();
        let next = self.next.clone();
        panel = panel.child(
            canvas(
                move |bounds, window, _| {
                    if window.content_mask().bounds.intersects(&bounds) {
                        if let Some(PlotRequest {
                            panel_width,
                            panel_height,
                            plot_type,
                            max_points,
                            ..
                        }) = &mut def.request
                        {
                            *panel_width = Some(f32::from(bounds.size.width).round() as u32);
                            *panel_height = Some(f32::from(bounds.size.height).round() as u32);
                            if *plot_type == dokime_sdk::PlotKind::TimeSeries as i32 {
                                let budget = u64::from(panel_width.unwrap_or(1).max(1)) * 4;
                                *max_points = Some(max_points.map_or(budget, |limit| limit.min(budget)));
                            }
                        }
                        next.borrow_mut().insert(id, def);
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        if !visible {
            return panel;
        }
        let id = key;
        if let Some(view) = self.views.get(&id) {
            panel = panel.child(div().flex_1().min_h_0().child(view.clone()));
        }
        if let Some(label) = self.error.as_ref().or(self.labels.get(&id)) {
            panel = panel.child(label.clone())
        } else if !self.views.contains_key(&id) {
            panel = panel.child("Waiting for Samples")
        }
        let key = id.clone();
        let choices = choices.clone();
        let settings = Button::new(SharedString::from(format!("settings-{id}"))).small().label("Plot Settings").on_click(cx.listener(
            move |doc, _, window, cx| {
                let weak = cx.weak_entity();
                let key = key.clone();
                let choices = choices.clone();
                let current = doc.panels.settings.get(&key).cloned().unwrap_or_default();
                window.open_dialog(cx, move |d, _, _| {
                    let buttons = h_flex().gap_2().children([None, Some(5usize), Some(30), Some(60)].into_iter().map(|seconds| {
                        let weak = weak.clone();
                        let key = key.clone();
                        Button::new(("window", seconds.unwrap_or_default()))
                            .label(seconds.map_or_else(|| "All".to_owned(), |s| s.to_string()))
                            .on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |doc, cx| {
                                    doc.panels.settings.entry(key.clone()).or_default().seconds = seconds.map(|s| s as f64);
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            })
                    }));
                    let traces = v_flex().id("traces").max_h(px(320.)).overflow_y_scroll().gap_1().children(
                        choices.iter().enumerate().map(|(i, y)| {
                            let y = y.clone();
                            let key = key.clone();
                            let weak = weak.clone();
                            let label = format!("{} {}", if current.added.contains(&y) { "Remove" } else { "Add" }, y.label);
                            Button::new(("trace", i)).label(label).on_click(move |_, window, cx| {
                                let _ = weak.update(cx, |doc, cx| {
                                    let added = &mut doc.panels.settings.entry(key.clone()).or_default().added;
                                    if added.contains(&y) {
                                        added.retain(|a| a != &y);
                                    } else {
                                        added.push(y.clone());
                                    }
                                    cx.notify();
                                });
                                window.close_dialog(cx);
                            })
                        }),
                    );

                    d.centered()
                        .title("Plot Settings")
                        .child(v_flex().gap_3().child("Window [s]").child(buttons).child("Traces").child(traces))
                });
            },
        ));
        let stats = self.stats.get(&id).cloned();
        panel = panel.child(h_flex().gap_2().child(settings).child(
            Button::new(SharedString::from(format!("stats-{id}"))).small().label("Statistics").on_click(move |_, window, cx| {
                let stats = stats.clone();
                window.open_dialog(cx, move |d, _, _| {
                    d.centered()
                        .title("Statistics")
                        .child(v_flex().children(stats.clone()).when(stats.is_none(), |v| v.child("Waiting for Statistics")))
                });
            }),
        ));
        panel
    }
}

#[derive(Default, Clone)]
struct Settings {
    seconds: Option<f64>,
    added: Vec<dokime_sdk::DataExpression>,
}

#[derive(Default)]
struct Statistics {
    rows: Vec<[String; 8]>,
}

impl Render for Statistics {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let header = ["Trace", "Count", "Min", "Max", "Mean", "Median", "Std Dev", "RMS"].map(str::to_owned);
        v_flex().id("statistics").max_h(px(320.)).overflow_y_scroll().children(
            std::iter::once(&header)
                .chain(&self.rows)
                .map(|row| h_flex().gap_1().children(row.iter().map(|s| div().flex_1().child(s.clone())))),
        )
    }
}
