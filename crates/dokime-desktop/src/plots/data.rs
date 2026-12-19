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
use dokime_client_internal::{DocumentPlotDefinition, PlotWindow, PlotsSnapshotsWatchOptions};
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
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;
use tonic::Status;

type Selection = HashMap<String, Option<DocumentPlotDefinition>>;

#[derive(Default)]
pub(crate) struct Panels {
    next: Rc<RefCell<Selection>>,
    cards: HashMap<String, Card>,
    settings: HashMap<String, Settings>,
    markers: Vec<dokime_plots::Marker>,
    dark: bool,
}

#[derive(Default)]
struct Card {
    watch: Option<Watch>,
    view: Option<Entity<PlotView>>,
    label: Option<String>,
    stats: Option<Entity<Statistics>>,
    source_markers: Vec<dokime_plots::Marker>,
}

struct Watch {
    definition: DocumentPlotDefinition,
    _worker: Task<()>,
    _delivery: Task<()>,
}

#[derive(Default)]
struct Frame {
    plot: Option<Plot>,
    label: Option<String>,
    stats: Vec<[String; 8]>,
    behind: u64,
}

fn theme(cx: &App) -> Theme {
    if cx.theme().mode == ThemeMode::Dark { Theme::dark() } else { Theme::light() }
}

async fn stream(host: host::Session, definition: DocumentPlotDefinition, theme: Theme, tx: &mpsc::Sender<Frame>) -> Result<(), Status> {
    let Some(descriptor) = plots::descriptor(&definition) else { return Err(Status::invalid_argument("Plot Unavailable")) };
    let mut watch = host
        .client()
        .plots
        .snapshots
        .watch_with(
            definition.request.into_iter().collect(),
            PlotsSnapshotsWatchOptions {
                context: context(&host)?,
                ..Default::default()
            },
        )
        .await?;
    let mut live = LivePlot::default();
    let format = definition.presentation.as_ref().and_then(|p| p.x_format.as_ref());
    let start = Instant::now();
    while let Some(update) = watch.next().await? {
        if update.resync_required.is_some() {
            return Err(Status::aborted("Plot Data Changed"));
        }
        let now = start.elapsed().as_millis() as u64;
        for change in update.updates {
            if change.envelope.is_none() {
                continue;
            }
            let before = live.data_revision();
            live.apply(change, now).map_err(Status::data_loss)?;
            let changed = live.data_revision() != before;
            let append_id = live.append_id();
            let mut frame = Frame {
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
                        match plots::project(&descriptor, envelope, format, append_id, &theme, |_, _| None) {
                            Ok(plot) => frame.plot = Some(plot),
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

            if tx.send(frame).await.is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

impl Card {
    fn annotate(&mut self, plot: &mut Plot, markers: &[dokime_plots::Marker], new: bool) {
        let axes = match plot {
            Plot::TimeSeries(p) => &mut p.axes,
            Plot::Xy(p) => &mut p.axes,
            Plot::XyInterval(p) => &mut p.axes,
            Plot::Contour(p) => &mut p.axes,
            _ => return,
        };
        if new {
            self.source_markers.clone_from(&axes.markers)
        } else {
            axes.markers.clone_from(&self.source_markers)
        }
        plots::add_markers(plot, markers);
    }

    fn apply(&mut self, mut frame: Frame, markers: &[dokime_plots::Marker], cx: &mut Context<Document>) {
        if self.view.is_some() && frame.label.as_deref() == Some("Waiting for Samples") {
            frame.label = None
        }
        if self.label != frame.label {
            self.label = frame.label;
            cx.notify();
        }
        if !frame.stats.is_empty() {
            self.stats.get_or_insert_with(|| cx.new(|_| Statistics::default())).update(cx, |table, cx| {
                table.rows = frame.stats;
                cx.notify();
            });
        }
        if let Some(plot) = &mut frame.plot {
            self.annotate(plot, markers, true);
        }
        let behind = Some(Duration::from_millis(frame.behind));
        if let Some(view) = &self.view {
            view.update(cx, |view, cx| {
                view.set_behind(behind, cx);
                if let Some(plot) = frame.plot {
                    view.set_plot(plot, cx)
                }
            });
        } else if let Some(plot) = frame.plot {
            let view = cx.new(|cx| {
                let mut view = PlotView::new(plot, Viewport::new(Mode::Fit), theme(cx));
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
            self.view = Some(view);
            cx.notify();
        }
    }
}

impl Panels {
    #[cfg(test)]
    pub(crate) fn painted(&self, cx: &App) -> bool {
        self.cards.values().filter_map(|c| c.view.as_ref()).any(|v| !v.read(cx).stats().paint.is_empty())
    }

    pub(crate) fn annotations<'a>(
        &mut self, prompts: &[dokime_client_internal::PromptView], notes: impl Iterator<Item = &'a dokime_sdk::OperatorNote>,
        cx: &mut Context<Document>,
    ) {
        let theme = theme(cx);
        let mut markers = plots::prompt_markers(prompts, &theme);
        markers.extend(plots::note_markers(notes, &theme));
        let dark = cx.theme().mode == ThemeMode::Dark;
        if self.markers == markers && self.dark == dark {
            return;
        }
        for card in self.cards.values_mut() {
            if self.dark != dark {
                card.watch = None;
            }
            if let Some(view) = card.view.clone() {
                view.update(cx, |v, cx| {
                    v.theme = theme.clone();
                    card.annotate(&mut v.plot, &markers, false);
                    v.revision += 1;
                    cx.notify();
                });
            }
        }
        self.dark = dark;
        self.markers = markers;
    }

    pub(crate) fn begin(&mut self, host: Option<host::Session>, window: &mut Window, cx: &mut Context<Document>) {
        let Some(host) = host else { return };
        self.track(window, cx, move |definition, tx, cx| {
            let host = host.clone();
            let theme = theme(cx);
            client::unary(
                cx,
                async move {
                    if let Err(e) = stream(host, definition, theme, &tx).await {
                        let _ = tx
                            .send(Frame {
                                label: Some(format!("Stale · {}", e.message())),
                                ..Default::default()
                            })
                            .await;
                    }
                },
                |_, _, _| {},
            )
        });
    }

    fn track(
        &mut self, window: &mut Window, cx: &mut Context<Document>,
        open: impl Fn(DocumentPlotDefinition, mpsc::Sender<Frame>, &Context<Document>) -> Task<()> + 'static,
    ) {
        self.next = Default::default();
        let next = self.next.clone();
        let weak = cx.weak_entity();
        window.on_next_frame(move |_, cx| {
            let _ = weak.update(cx, |doc, cx| {
                let panels = &mut doc.panels;
                if !Rc::ptr_eq(&panels.next, &next) {
                    return;
                }
                let selection = next.take();
                panels.cards.retain(|id, _| selection.contains_key(id));
                for (id, definition) in selection {
                    let card = panels.cards.entry(id.clone()).or_default();
                    let Some(definition) = definition else {
                        card.watch = None;
                        continue;
                    };
                    if card.watch.as_ref().is_some_and(|w| w.definition == definition) {
                        continue;
                    }
                    let (tx, mut rx) = mpsc::channel(1);
                    let worker = open(definition.clone(), tx, cx);
                    let delivery = cx.spawn(async move |weak, cx| {
                        while let Some(frame) = rx.recv().await {
                            let _ = weak.update(cx, |doc, cx| {
                                let panels = &mut doc.panels;
                                if let Some(card) = panels.cards.get_mut(&id) {
                                    card.apply(frame, &panels.markers, cx);
                                }
                            });
                        }
                    });
                    card.watch = Some(Watch {
                        definition,
                        _worker: worker,
                        _delivery: delivery,
                    });
                }
            });
        });
    }

    pub(crate) fn panel(
        &self, def: &DocumentPlotDefinition, heading: Option<&str>, choices: &std::sync::Arc<[dokime_sdk::DataExpression]>,
        cx: &mut Context<Document>,
    ) -> Div {
        let mut def = def.clone();
        let Some(request) = def.request.as_mut() else { return div().child("Plot Unavailable") };
        let Some(id) = request.plot_id.clone() else { return div().child("Plot Unavailable") };
        let card = self.cards.get(&id);
        let view = card.and_then(|c| c.view.as_ref());
        // An execution watch follows published samples beyond the document's current read cut.
        request.at = None;
        if let Some(settings) = self.settings.get(&id) {
            request.window_s = settings.seconds;
            for y in &settings.added {
                if !request.y_expressions.contains(y) {
                    request.y_expressions.push(y.clone());
                    def.traces.push(dokime_sdk::Trace { y: Some(y.clone()), ..Default::default() });
                }
            }
        }
        if let Some(viewport) = view.map(|v| v.read(cx).viewport()).filter(|v| v.holds_x()) {
            request.viewport = Some(PlotWindow { from: viewport.x.min, to: viewport.x.max });
        }
        let key = id.clone();
        let mut panel = v_flex().relative().h(px(300.)).w_full().bg(cx.theme().popover);
        let title = heading.or_else(|| def.metadata.as_ref().map(|m| m.label.as_str())).unwrap_or_default().to_owned();
        let next = self.next.clone();
        panel = panel.child(
            canvas(
                move |bounds, window, _| {
                    let mask = window.content_mask().bounds;
                    // Keep two screens of requests warm in either scroll direction.
                    let near = mask.dilate(mask.size.height * 2.).intersects(&bounds);
                    if near && let Some(r) = def.request.as_mut() {
                        let width = f32::from(bounds.size.width).round() as u32;
                        r.panel_width = Some(width);
                        r.panel_height = Some(f32::from(bounds.size.height).round() as u32);
                        if r.plot_type == dokime_sdk::PlotKind::TimeSeries as i32 {
                            let budget = u64::from(width.max(1)) * 4;
                            r.max_points = Some(r.max_points.unwrap_or(budget).min(budget));
                        }
                    }
                    next.borrow_mut().insert(id, near.then_some(def));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );

        let id = key;
        if let Some(view) = view {
            panel = panel.child(div().flex_1().min_h_0().child(view.clone()));
        }
        if let Some(label) = card.and_then(|c| c.label.as_ref()) {
            panel = panel.child(label.clone())
        } else if view.is_none() {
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
        let stats = card.and_then(|c| c.stats.clone());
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
        if let Some(view) = view {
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
            doc.panels.cards.entry("p".into()).or_default().view = Some(view.clone());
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

    #[gpui_kit::test]
    fn zoom_survives_scrolling(cx: &mut TestAppContext) {
        use crate::document::tests::{act, open};
        use dokime_plots::{TimeSeries, Trace};
        use gpui_kit::{
            InteractiveElement, ParentElement, ScrollDelta, StatefulInteractiveElement, Styled, Task,
            base::Root,
            component::v_flex,
            div, point, px,
            test::{TestSupportExt, TestWindowExt},
        };
        use std::{cell::RefCell, rc::Rc};

        struct Report(Entity<Document>, Rc<RefCell<Vec<String>>>);
        impl Render for Report {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let requests = self.1.clone();
                self.0.update(cx, |doc, cx| {
                    doc.panels.track(w, cx, move |definition, tx, _| {
                        let request = definition.request.unwrap();
                        requests.borrow_mut().push(request.plot_id.unwrap());
                        // Only the initial openings supply data.
                        if requests.borrow().len() <= 2 {
                            let trace = Trace {
                                x: vec![0., 1.].into(),
                                y: vec![1., 2.].into(),
                                ..Default::default()
                            };
                            let plot = TimeSeries { y: vec![trace], ..Default::default() };
                            tx.try_send(super::Frame {
                                plot: Some(plot.into()),
                                ..Default::default()
                            })
                            .unwrap();
                        }
                        Task::ready(())
                    });
                    let mut panel = |name: &str| {
                        let mut def = DocumentPlotDefinition::default();
                        def.request.get_or_insert_default().plot_id = Some(name.into());
                        doc.panels.panel(&def, Some(name), &Default::default(), cx).flex_shrink_0()
                    };
                    v_flex()
                        .id("story")
                        .size_full()
                        .overflow_y_scroll()
                        .test_support()
                        .child(panel("Signal"))
                        .child(div().h(px(1940.)).flex_shrink_0())
                        .child(panel("Other"))
                        .child(div().h(px(600.)).flex_shrink_0())
                })
            }
        }
        let (window, doc) = open(cx, String::new(), 420.);
        let requests = Rc::new(RefCell::new(Vec::new()));
        window
            .update(cx, |root, w, cx| {
                let report = cx.new(|cx| {
                    cx.observe(&doc, |_, _, cx| cx.notify()).detach();
                    Report(doc.clone(), requests.clone())
                });
                *root = Root::new(report, w, cx);
                cx.notify();
            })
            .unwrap();
        for _ in 0..5 {
            act(window, cx, |_, _| {});
        }
        assert_eq!(requests.borrow().len(), 2);
        act(window, cx, |w, cx| w.drag(point(px(130.), px(115.)), point(px(270.), px(215.)), cx));
        for _ in 0..3 {
            act(window, cx, |_, _| {});
        }
        let view = doc.read_with(cx, |doc, _| doc.panels.cards["Signal"].view.clone().unwrap());
        let zoom = view.read_with(cx, |v, _| v.viewport());
        assert!(zoom.holds_x());
        assert_eq!(requests.borrow().len(), 3);
        let scroll = |w: &mut Window, cx: &mut gpui_kit::App, y| w.scroll("story", ScrollDelta::Pixels(point(px(0.), px(y))), cx);
        act(window, cx, |w, cx| scroll(w, cx, -2200.));
        act(window, cx, |w, _| assert!(w.find("Plot Settings-Other").visible()));
        assert!(doc.read_with(cx, |doc, _| doc.panels.cards["Signal"].watch.is_none()));
        act(window, cx, |w, cx| {
            let before = view.read(cx).stats().paint.len();
            scroll(w, cx, 2200.);
            assert!(w.find("Reset View-Signal").visible());
            assert!(view.read(cx).stats().paint.len() > before);
            assert_eq!(view.read(cx).viewport(), zoom);
        });
        act(window, cx, |_, _| {});
        assert_eq!(requests.borrow().len(), 4);
        assert_eq!(requests.borrow().iter().filter(|id| *id == "Other").count(), 1);
    }
}
