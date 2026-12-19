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
    assets::IconName,
    base::TestTextExt,
    component::{ActiveTheme, Sizable, ThemeMode, WindowExt, button::Button, button::ButtonVariants, h_flex, v_flex},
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
    dark: bool,
    active: Selection,
    prompts: Vec<dokime_client_internal::PromptView>,
    notes: Vec<dokime_sdk::OperatorNote>,
    markers_changed: bool,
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
    host: host::Session, selection: Selection, markers: Vec<dokime_plots::Marker>, theme: Theme, tx: mpsc::Sender<Vec<Frame>>,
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
            let Some(definition) = selection.get(&id) else { continue };
            let Some(descriptor) = plots::descriptor(definition) else { continue };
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
                        match plots::project(
                            &descriptor,
                            envelope,
                            definition.presentation.as_ref().and_then(|p| p.x_format.as_ref()),
                            append_id,
                            &theme,
                            |_, _| None,
                        ) {
                            Ok(mut plot) => {
                                plots::add_markers(&mut plot, &markers);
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

    pub(crate) fn annotations(&mut self, prompts: &[dokime_client_internal::PromptView], notes: Vec<dokime_sdk::OperatorNote>) {
        if prompts != self.prompts || notes != self.notes {
            self.prompts = prompts.to_vec();
            self.notes = notes;
            self.markers_changed = true;
        }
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
        let dark = cx.theme().mode == ThemeMode::Dark;
        if self.active == next && !self.markers_changed && self.dark == dark {
            return;
        }
        if dark != self.dark {
            self.dark = dark;
            for view in self.views.values() {
                view.update(cx, |v, cx| {
                    v.theme = if dark { Theme::dark() } else { Theme::light() };
                    v.revision += 1;
                    cx.notify();
                });
            }
        }
        self.watch = None;
        self.active = next;
        self.markers_changed = false;
        self.views.retain(|id, _| self.active.contains_key(id));
        self.stats.retain(|id, _| self.active.contains_key(id));
        self.labels.clear();
        self.error = None;
        cx.notify();
        let Some(host) = host.filter(|_| !self.active.is_empty()) else { return };
        let theme = if dark { Theme::dark() } else { Theme::light() };
        let (tx, mut rx) = mpsc::channel(1);
        let mut markers = plots::prompt_markers(&self.prompts, &theme);
        markers.extend(plots::note_markers(self.notes.iter(), &theme));
        let worker = client::unary(cx, stream(host, self.active.clone(), markers, theme.clone(), tx), |doc, result, cx| {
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
                                    let view = cx.new(|_| {
                                        let mut view = PlotView::new(plot, Viewport::new(Mode::Fit), theme.clone());
                                        view.card = true;
                                        view
                                    });
                                    let mut previous = None;
                                    cx.observe(&view, move |_, view, cx| {
                                        let v = view.read(cx).viewport();
                                        let held = (v.mode != Mode::Fit).then_some((v.mode, v.x));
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
        &self, def: &DocumentPlotDefinition, heading: Option<&str>, choices: &std::sync::Arc<[dokime_sdk::DataExpression]>,
        cx: &mut Context<Document>,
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
                && viewport.holds_x()
            {
                request.viewport = Some(PlotWindow { from: viewport.x.min, to: viewport.x.max });
            }
        }
        let visible = self.active.contains_key(&id);
        let key = id.clone();
        let mut panel = v_flex().relative().h(px(300.)).w_full().bg(cx.theme().popover);
        let title = heading.or_else(|| def.metadata.as_ref().map(|m| m.label.as_str())).unwrap_or_default().to_owned();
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
            return v_flex().w_full().pt(px(32.)).bg(cx.theme().popover).child(panel);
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
        let action = |name: &'static str, icon: IconName| {
            Button::new(SharedString::from(format!("{name}-{id}"))).small().ghost().icon(icon).tooltip(name).accessibility_label(name)
        };
        let settings = action("Plot Settings", IconName::Settings).on_click(cx.listener(move |doc, _, window, cx| {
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
                let traces =
                    v_flex().id("traces").max_h(px(320.)).overflow_y_scroll().gap_1().children(choices.iter().enumerate().map(|(i, y)| {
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
                    }));

                d.centered().title("Plot Settings").child(v_flex().gap_3().child("Window [s]").child(buttons).child("Traces").child(traces))
            });
        }));
        let stats = self.stats.get(&id).cloned();
        let mut toolbar = h_flex()
            .items_center()
            .px_2()
            .pt_1()
            .gap_1()
            .child(div().flex_1().min_w_0().truncate().text_lg().child(title.clone()).test_text(title.clone()))
            .child(settings)
            .child(action("Statistics", IconName::ChartColumn).on_click(move |_, window, cx| {
                let stats = stats.clone();
                window.open_dialog(cx, move |d, _, _| {
                    d.centered()
                        .title("Statistics")
                        .child(v_flex().children(stats.clone()).when(stats.is_none(), |v| v.child("Waiting for Statistics")))
                });
            }));
        if let Some(view) = self.views.get(&id) {
            if view.read(cx).viewport().mode != Mode::Fit {
                let view = view.clone();
                toolbar =
                    toolbar.child(action("Reset View", IconName::RotateCcw).on_click(move |_, _, cx| view.update(cx, |v, cx| v.reset(cx))));
            }
            for (name, icon, save) in [("Copy Image", IconName::Copy, false), ("Save Image", IconName::Download, true)] {
                let view = view.clone();
                let title = title.clone();
                toolbar =
                    toolbar.child(action(name, icon).on_click(move |_, _, cx| view.update(cx, |v, cx| v.export(save, title.clone(), cx))));
            }
        }
        v_flex().w_full().bg(cx.theme().popover).child(toolbar).child(panel)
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

#[cfg(test)]
mod tests {
    use super::{Document, DocumentPlotDefinition, Mode, PlotView, Theme, Viewport};
    use gpui_kit::{AppContext, ClipboardEntry, Context, Entity, IntoElement, Render, TestAppContext, Window};
    #[gpui_kit::test]
    fn narrow_plot_toolbar(cx: &mut TestAppContext) {
        use crate::document::tests::{act, open};
        use dokime_plots::{TimeSeries, Trace};
        use gpui_kit::{base::Root, test::TestWindowExt};
        struct Panel(Entity<Document>, DocumentPlotDefinition);
        impl Render for Panel {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |doc, cx| doc.panels.panel(&self.1, Some("Signal"), &Default::default(), cx))
            }
        }
        let (window, doc) = open(cx, String::new(), 340.);
        let mut def = DocumentPlotDefinition::default();
        def.request.get_or_insert_default().plot_id = Some("p".into());
        let plot = TimeSeries {
            y: vec![Trace {
                x: vec![0., 1.].into(),
                y: vec![1., 2.].into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let view = cx.new(|_| PlotView::new(plot.into(), Viewport::new(Mode::Fit), Theme::light()));
        doc.update(cx, |doc, cx| {
            doc.panels.active.insert("p".into(), def.clone());
            doc.panels.views.insert("p".into(), view.clone());
            view.update(cx, |view, cx| view.pan(0.1, 0., cx));
        });
        window
            .update(cx, |root, w, cx| {
                let panel = cx.new(|cx| {
                    cx.observe(&view, |_, _, cx| cx.notify()).detach();
                    Panel(doc.clone(), def)
                });
                *root = Root::new(panel, w, cx);
                cx.notify();
            })
            .unwrap();
        for _ in 0..3 {
            act(window, cx, |_, _| {});
        }
        act(window, cx, |w, cx| {
            w.click("Reset View-p", cx);
            w.click("Plot Settings-p", cx);
            w.click(("window", 5usize), cx);
        });
        assert_eq!(view.read_with(cx, |v, _| v.viewport.mode), Mode::Fit);
        assert_eq!(doc.read_with(cx, |d, _| d.panels.settings["p"].seconds), Some(5.));
        act(window, cx, |w, cx| {
            w.click("Statistics-p", cx);
            w.press("escape", cx);
        });
        act(window, cx, |w, cx| w.click("Copy Image-p", cx));
        let bytes = cx.update(|cx| {
            let item = cx.read_from_clipboard().unwrap();
            let [ClipboardEntry::Image(image)] = item.entries() else { panic!("expected a plot image") };
            image.bytes.clone()
        });
        assert!(bytes.starts_with(b"\x89PNG"));
        act(window, cx, |w, cx| w.click("Save Image-p", cx));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Signal.png");
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        cx.run_until_parked();
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}
