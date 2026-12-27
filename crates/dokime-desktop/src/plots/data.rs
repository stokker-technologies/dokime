// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{PlotEvent, PlotView};
use crate::settings_page::file::Density;
use crate::{
    client,
    connection::host,
    document::{Document, context},
};
use dokime_client_internal::{DocumentPlotDefinition, DocumentScope, PlotWindow, PlotsSnapshotsWatchOptions};
use dokime_plots::{
    color::Theme,
    model::Plot,
    view::{Mode, Viewport},
};
use dokime_presentation::plots::{self, WINDOWS, live::LivePlot, window_label};
use gpui_kit::{
    assets::IconName,
    base::TestTextExt,
    component::{
        ActiveTheme, Disableable, Selectable, Sizable, ThemeMode, button::Button, button::ButtonVariants, h_flex, menu::DropdownMenu,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};
use tokio::sync::mpsc;
use tonic::Status;

type Selection = HashMap<String, Option<DocumentPlotDefinition>>;

#[derive(Default)]
pub(crate) struct Panels {
    next: Rc<RefCell<Selection>>,
    cards: HashMap<String, Card>,
    settings: HashMap<String, Settings>,
    toolbars: RefCell<HashMap<String, Entity<Toolbar>>>,
    /// Whether assistive technology reads the window, which sees nothing of a view drawn from its cache.
    read_aloud: bool,
    /// The document's Time Window once the viewer picks one; `None` keeps the default: the last
    /// minute while the run is live, the whole run once it ended. A plot's own window wins.
    pub(crate) window: Option<Option<f64>>,
    /// Each plot's traces as the document last bound them, read by Plot Settings.
    bound: RefCell<HashMap<String, Vec<dokime_sdk::Trace>>>,
    markers: Vec<dokime_plots::Marker>,
    dark: bool,
    /// Whether the run still takes samples.
    live: bool,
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
    stats: dokime_plots::legend::Statistics,
    behind: u64,
}

fn theme(cx: &App) -> Theme {
    if cx.theme().mode == ThemeMode::Dark { Theme::dark() } else { Theme::light() }
}

async fn stream(host: host::Session, definition: DocumentPlotDefinition, theme: Theme, tx: &mpsc::Sender<Frame>) -> Result<(), Status> {
    let Some(descriptor) = plots::descriptor(&definition) else { return Err(Status::invalid_argument("Plot Unavailable")) };
    let open = host.client().plots.snapshots.watch_with(
        definition.request.into_iter().collect(),
        PlotsSnapshotsWatchOptions {
            context: context(&host)?,
            ..Default::default()
        },
    );
    let mut watch = host::Watch::open(open).await?;
    let mut live = LivePlot::default();
    let format = definition.presentation.as_ref().and_then(|p| p.x_format.as_ref());
    let start = tokio::time::Instant::now();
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
                stats: Default::default(),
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
                    frame.stats = plots::statistics(&descriptor, payload);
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
    /// The seconds this plot shows of a run that still takes samples, infinite for all of them.
    fn window(&self, live: bool) -> Option<f64> {
        let request = self.watch.as_ref()?.definition.request.as_ref()?;
        live.then(|| request.window_s.unwrap_or(f64::INFINITY))
    }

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

    fn apply(&mut self, mut frame: Frame, markers: &[dokime_plots::Marker], live: bool, cx: &mut Context<Document>) {
        let window = self.window(live);
        if self.view.is_some() && frame.label.as_deref() == Some("Waiting for Samples") {
            frame.label = None
        }
        if self.label != frame.label {
            self.label = frame.label;
            cx.notify();
        }
        let frame_updated = frame.plot.is_some();
        let stats = std::mem::take(&mut frame.stats);
        if let Some(plot) = &mut frame.plot {
            self.annotate(plot, markers, true);
        }
        let behind = Some(Duration::from_millis(frame.behind));
        if let Some(view) = &self.view {
            view.update(cx, |view, cx| {
                view.set_behind(behind, cx);
                if live && view.window != window {
                    // The viewer asked for another time window, so a locked plot shows it too.
                    view.release(cx);
                }
                if let Some(plot) = frame.plot {
                    view.set_plot(plot, cx)
                }
                view.set_window(window, cx);
            });
        } else if let Some(plot) = frame.plot {
            let view = cx.new(|cx| {
                // The card's statistics table is the legend, so the plot draws none of its own.
                let mut viewport = Viewport::new(Mode::Fit);
                viewport.legend = false;
                let mut view = PlotView::new(plot, viewport, theme(cx));
                view.card = true;
                view.set_window(window, cx);
                view
            });
            cx.subscribe(&view, |doc, view, event, cx| {
                if let PlotEvent::Locked(at) = event
                    && let Some(clock) = view.read(cx).plot.clock()
                {
                    doc.panels.lock(clock, *at, cx);
                }
            })
            .detach();
            let legend = view.clone();
            self.stats = Some(cx.new(|cx| Statistics::new(legend, cx)));
            let mut previous = None;
            cx.observe(&view, move |_, view, cx| {
                let v = view.read(cx).viewport();
                let held = (v.mode != Mode::Fit).then(|| (v.mode, v.holds_x().then_some(v.x)));
                if previous != held {
                    previous = held;
                    cx.notify();
                }
            })
            .detach();
            self.view = Some(view);
            cx.notify();
        }
        if (frame_updated || !stats.rows.is_empty())
            && let Some(table) = &self.stats
        {
            table.update(cx, |table, cx| {
                table.data = stats;
                table.update(cx);
            });
        }
    }
}

impl Panels {
    fn views(&self) -> impl Iterator<Item = &Entity<PlotView>> {
        self.cards.values().filter_map(|card| card.view.as_ref())
    }

    /// Locks the cursor of every plot on `clock`, on screen or not, or releases them all.
    fn lock(&self, clock: Option<f64>, at: Option<f64>, cx: &mut Context<Document>) {
        for view in self.views().filter(|view| view.read(cx).plot.clock() == Some(clock)).cloned().collect::<Vec<_>>() {
            view.update(cx, |view, cx| view.lock_with(at, cx));
        }
    }

    fn apply(&mut self, id: &str, frame: Frame, cx: &mut Context<Document>) {
        let Some(card) = self.cards.get_mut(id) else { return };
        let new = card.view.is_none();
        card.apply(frame, &self.markers, self.live, cx);
        // A plot that loads while the others are locked joins them.
        if let Some(view) = card.view.clone().filter(|_| new)
            && let Some(clock) = view.read(cx).plot.clock()
        {
            let locked =
                self.views().map(|view| view.read(cx)).filter(|view| view.plot.clock() == Some(clock)).find_map(|view| view.locked);
            view.update(cx, |view, cx| view.lock_with(locked.map(|(x, _)| x), cx));
        }
    }

    #[cfg(test)]
    pub(crate) fn sample(&mut self, key: &str, plot: Plot, cx: &mut Context<Document>) {
        self.cards.entry(key.into()).or_default();
        self.apply(key, Frame { plot: Some(plot), ..Default::default() }, cx);
    }

    #[cfg(test)]
    pub(crate) fn painted(&self, cx: &App) -> bool {
        self.views().any(|v| !v.read(cx).stats().paint.is_empty())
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
                    for plot in std::iter::once(&mut v.plot).chain(&mut v.newest) {
                        card.annotate(plot, &markers, false);
                    }
                    v.revision += 1;
                    cx.notify();
                });
            }
        }
        self.dark = dark;
        self.markers = markers;
    }

    pub(crate) fn begin(&mut self, host: Option<host::Session>, live: bool, window: &mut Window, cx: &mut Context<Document>) {
        if self.live != live {
            self.live = live;
            for card in self.cards.values() {
                if let Some(view) = &card.view {
                    view.update(cx, |view, cx| view.set_window(card.window(live), cx));
                }
            }
        }
        let Some(host) = host else { return };
        self.track(window, cx, move |definition, tx, cx| {
            let host = host.clone();
            let theme = theme(cx);
            client::unary(
                cx,
                async move {
                    loop {
                        match stream(host.clone(), definition.clone(), theme.clone(), &tx).await {
                            ref reply if host::reopen(live, reply) => continue,
                            Err(e) => {
                                let _ = tx
                                    .send(Frame {
                                        label: Some(format!("Stale · {}", crate::client::reason(&e))),
                                        ..Default::default()
                                    })
                                    .await;
                            }
                            Ok(()) => {}
                        }
                        break;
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
        self.read_aloud = window.is_a11y_active();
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
                panels.toolbars.borrow_mut().retain(|id, _| selection.contains_key(id));
                for (id, definition) in selection {
                    let card = panels.cards.entry(id.clone()).or_default();
                    let Some(definition) = definition else {
                        card.watch = None;
                        continue;
                    };
                    if card.watch.as_ref().is_some_and(|w| w.definition == definition) {
                        continue;
                    }
                    if let Some(view) = &card.view
                        && card.watch.as_ref().is_none_or(|w| w.definition.traces != definition.traces)
                    {
                        view.update(cx, |view, _| view.restart());
                    }
                    let (tx, mut rx) = mpsc::channel(1);
                    let worker = open(definition.clone(), tx, cx);
                    let delivery = cx.spawn(async move |weak, cx| {
                        while let Some(frame) = rx.recv().await {
                            let _ = weak.update(cx, |doc, cx| doc.panels.apply(&id, frame, cx));
                        }
                    });
                    card.watch = Some(Watch {
                        definition,
                        _worker: worker,
                        _delivery: delivery,
                    });
                    // Its panel now shows that it loads.
                    cx.notify();
                }
            });
        });
    }

    pub(crate) fn panel(
        &self, def: &DocumentPlotDefinition, heading: Option<(&str, &str)>, target: Option<DocumentScope>, live: bool,
        cx: &mut Context<Document>,
    ) -> Div {
        let mut original = def.clone();
        if let Some(request) = &mut original.request {
            // It moves on as the run does, which is no change to the card.
            request.at = None;
        }
        let mut def = def.clone();
        let Some(request) = def.request.as_mut() else { return div().child("Plot Unavailable") };
        let Some(id) = request.plot_id.clone() else { return div().child("Plot Unavailable") };
        let card = self.cards.get(&id);
        let view = card.and_then(|c| c.view.as_ref());
        // A live watch follows published samples beyond the document's current read cut.
        request.at = None;
        self.bound.borrow_mut().insert(id.clone(), def.traces.clone());
        let own = self.settings.get(&id).and_then(|s| s.window);
        request.window_s = own.unwrap_or_else(|| self.window(live).unwrap_or(request.window_s.filter(|_| live)));
        if let Some(settings) = self.settings.get(&id) {
            // The viewer's traces replace the document's in this plot's own request only.
            if let Some(Edit { shown: traces, .. }) = settings.traces.as_ref().filter(|e| e.base == def.traces) {
                // The document's fixed unit belongs to its own traces; the series carry theirs.
                request.unit = None;
                request.y_expressions = traces.iter().filter_map(|t| t.y.clone()).collect();
                request.color_expressions = if traces.iter().any(|t| t.color.is_some()) {
                    traces.iter().filter(|t| t.y.is_some()).map(|t| t.color.clone().unwrap_or_default()).collect()
                } else {
                    vec![]
                };
                def.traces = traces.clone();
            }
        }
        if let Some(viewport) = view.map(|v| v.read(cx).viewport()).filter(|v| v.holds_x()) {
            request.viewport = Some(PlotWindow { from: viewport.x.min, to: viewport.x.max });
        }
        let key = id.clone();
        // The chart sits inside the plot's one card, with no frame of its own.
        let mut panel = v_flex().relative().flex_shrink_0().h(px(300.) * crate::settings_page::plot_zoom(cx)).w_full();
        let (title, description) = heading
            .or_else(|| def.metadata.as_ref().map(|m| (m.label.as_str(), m.description.as_str())))
            .map_or_else(Default::default, |(t, d)| (t.to_owned(), d.to_owned()));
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
        let label = card.and_then(|c| c.label.as_deref());
        // One too far away to load shows nothing, as a spinner would redraw the window in every frame.
        if card.is_some_and(|c| c.watch.is_some()) && (view.is_none() || label.is_some()) {
            panel = panel.child(placeholder(label, live, view.is_some(), cx));
        }
        let toolbar = Toolbar {
            doc: cx.weak_entity(),
            zoomed: view.is_some_and(|v| v.read(cx).viewport().mode != Mode::Fit),
            view: view.cloned(),
            id: id.clone(),
            title: title.into(),
            own,
            original,
            target,
        };
        let shown = self.toolbars.borrow_mut().entry(id).or_insert_with(|| cx.new(|_| toolbar.clone())).clone();
        let changed = *shown.read(cx) != toolbar;
        if changed {
            shown.update(cx, |shown, _| *shown = toolbar);
        }
        let toolbar = part(shown, Toolbar::height(cx), !changed && !self.read_aloud);
        let legend = card.and_then(|c| c.stats.as_ref()).map(|table| {
            let height = table.read(cx).height(cx);
            part(table.clone(), height, !self.read_aloud)
        });
        // One card per plot: title and actions, the chart, its description, then the statistics
        // table that doubles as the legend.
        v_flex()
            .w_full()
            .min_w_0()
            .p_3()
            .gap_2()
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(toolbar)
            .child(panel)
            .when(!description.is_empty(), |c| c.child(div().text_sm().text_color(cx.theme().muted_foreground).child(description)))
            .children(legend)
    }
}

impl Panels {
    /// The document's Time Window: the viewer's pick, else the last minute while live.
    pub(crate) fn window(&self, live: bool) -> Option<Option<f64>> {
        self.window.or(live.then_some(Some(60.)))
    }
}

type Action = Rc<dyn Fn(&mut Window, &mut App)>;
/// Applies a value picked from a trace row menu.
type Pick = Rc<dyn Fn(&str, &mut App)>;

/// The Plot Settings dialog: it stays open while the viewer picks a window and edits traces.
/// Trace edits are saved with the document on the host, so the sealed report draws the same.
struct PlotSettings {
    doc: WeakEntity<Document>,
    key: String,
    def: DocumentPlotDefinition,
    target: Option<DocumentScope>,
    saving: bool,
    error: Option<String>,
}

impl PlotSettings {
    fn new(
        doc: WeakEntity<Document>, key: String, def: DocumentPlotDefinition, target: Option<DocumentScope>, cx: &mut Context<Self>,
    ) -> Self {
        if let Some(document) = doc.upgrade() {
            cx.observe(&document, |_, _, cx| cx.notify()).detach();
        }
        Self {
            doc,
            key,
            def,
            target,
            saving: false,
            error: None,
        }
    }

    fn change(&self, cx: &mut App, change: impl FnOnce(&mut Settings)) {
        let key = self.key.clone();
        let _ = self.doc.update(cx, |doc, cx| {
            let settings = doc.panels.settings.entry(key.clone()).or_default();
            let before = settings.traces.as_ref().map(|e| e.shown.clone());
            change(settings);
            if settings.traces.as_ref().map(|e| &e.shown) != before.as_ref()
                && let Some(view) = doc.panels.cards.get(&key).and_then(|c| c.view.clone())
            {
                view.update(cx, |view, cx| view.traces_changed(cx));
            }
            cx.notify();
        });
    }

    /// The traces shown now: the viewer's latest edit, else the document's binding.
    fn traces(&self, cx: &App) -> Vec<dokime_sdk::Trace> {
        self.doc
            .upgrade()
            .map(|d| {
                let panels = &d.read(cx).panels;
                let bound = panels.bound.borrow().get(&self.key).cloned().unwrap_or_else(|| self.def.traces.clone());
                match panels.settings.get(&self.key).and_then(|s| s.traces.clone()) {
                    Some(edit) if edit.base == bound => edit.shown,
                    _ => bound,
                }
            })
            .unwrap_or_else(|| self.def.traces.clone())
    }

    /// Saves `traces` (`None` restores the document's) and shows them at once; only this plot's
    /// watch restarts, since only its request changes.
    fn save(&mut self, traces: Option<Vec<dokime_sdk::Trace>>, cx: &mut Context<Self>) {
        // One save at a time, so a later edit never races an earlier one on the revision.
        if self.saving {
            return;
        }
        let Some(target) = self.target.clone() else { return };
        let Some(host) = self.doc.upgrade().and_then(|d| d.read(cx).session.read(cx).client.clone()) else { return };
        let shown = traces.clone().unwrap_or_else(|| self.def.document_traces.clone());
        let base = self
            .doc
            .upgrade()
            .and_then(|d| d.read(cx).panels.bound.borrow().get(&self.key).cloned())
            .unwrap_or_else(|| self.def.traces.clone());
        let before = self.doc.upgrade().and_then(|d| d.read(cx).panels.settings.get(&self.key).and_then(|s| s.traces.clone()));
        self.change(cx, |s| s.traces = Some(Edit { shown, base }));
        self.saving = true;
        self.error = None;
        let plot = self.key.clone();
        cx.spawn(async move |this, cx| {
            let result = async {
                let settings = &host.client().plots.settings;
                let current = settings
                    .get_with(
                        target.clone(),
                        plot.clone(),
                        dokime_client_internal::PlotsSettingsGetOptions {
                            context: context(&host)?,
                            ..Default::default()
                        },
                    )
                    .await?;
                let mut value = current.value.unwrap_or_default();
                value.traces = traces.unwrap_or_default();
                settings
                    .set_with(
                        target,
                        plot,
                        value,
                        current.revision,
                        dokime_client_internal::PlotsSettingsSetOptions {
                            context: context(&host)?,
                            ..Default::default()
                        },
                    )
                    .await
            }
            .await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                this.error = result.err().map(|e| crate::client::reason(&e).to_owned());
                // A rejected edit is not shown as saved: the plot goes back to what it drew.
                if this.error.is_some() {
                    this.change(cx, |s| s.traces = before);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for PlotSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use dokime_presentation::plots::traces;
        let current = self.doc.upgrade().and_then(|d| d.read(cx).panels.settings.get(&self.key).cloned()).unwrap_or_default();
        let this = cx.weak_entity();
        let options = std::iter::once(None).chain(WINDOWS.into_iter().map(Some));
        let windows = h_flex().gap_2().flex_wrap().children(options.enumerate().map(|(index, choice)| {
            let this = this.clone();
            Button::new(("window", index))
                .min_h(crate::settings_page::control_height(cx))
                .label(choice.map_or_else(|| "Document".to_owned(), window_label))
                .selected(current.window == choice)
                .on_click(move |_, _, cx| {
                    let _ = this.update(cx, |this, cx| this.change(cx, |s| s.window = choice));
                })
        }));
        let field = |title: &'static str, subtitle: &'static str, body: AnyElement| {
            v_flex()
                .gap_2()
                .child(
                    v_flex()
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle)),
                )
                .child(body)
        };
        let mut body = v_flex().gap_4().child(field(
            "Time Window",
            "How much of the run this plot shows. Document follows the document's Time Window.",
            windows.into_any_element(),
        ));
        let request = self.def.request.as_ref();
        let split = request.is_some_and(|r| r.series_by.is_some() || r.series_by_expression.is_some());
        let choices = self.def.trace_choices.clone();
        if self.target.is_none() || split || choices.is_empty() || self.def.traces.is_empty() {
            return body;
        }
        let kind = request.map_or(dokime_sdk::PlotKind::TimeSeries, |r| r.plot_type());
        let (axes, coloring) = traces::editable(kind);
        // A sigma band draws one colour per series, so colouring by a value has no effect there.
        let coloring = coloring && request.is_none_or(|r| r.xy_interval.is_none());
        let shown = self.traces(cx);
        let label = |f: &str| choices.iter().find(|c| traces::field(c) == Some(f)).map_or_else(|| f.to_owned(), |c| c.label.clone());
        let options: Vec<(String, String)> = choices.iter().filter_map(|c| traces::field(c).map(|f| (f.to_owned(), label(f)))).collect();
        let edit = {
            let (this, shown) = (this.clone(), shown.clone());
            move |index: usize, next: Option<dokime_sdk::Trace>| {
                let (this, shown) = (this.clone(), shown.clone());
                move |cx: &mut App| {
                    let mut traces = shown.clone();
                    match next.clone() {
                        Some(t) => traces[index] = t,
                        None => {
                            traces.remove(index);
                        }
                    }
                    let _ = this.update(cx, |this, cx| this.save(Some(traces), cx));
                }
            }
        };
        let saving = self.saving;
        let picker = |id: SharedString, current: String, options: Vec<(String, String)>, pick: Pick| {
            Button::new(id)
                .disabled(saving)
                .small()
                .outline()
                .min_h(crate::settings_page::control_height(cx))
                .label(current)
                .dropdown_caret(true)
                .dropdown_menu(move |menu, _, _| {
                    options.iter().fold(menu.scrollable(true), |menu, (value, title)| {
                        let (pick, value) = (pick.clone(), value.clone());
                        menu.item(crate::components::menu_item(title.clone()).on_click(move |_, _, cx| pick(&value, cx)))
                    })
                })
        };
        let plotted: Vec<String> = shown.iter().filter_map(|t| t.y.as_ref().and_then(traces::field).map(str::to_owned)).collect();
        let rows = shown.iter().enumerate().map(|(i, trace)| {
            let at = trace.y.as_ref().and_then(traces::field).unwrap_or_default().to_owned();
            let free: Vec<_> = options.iter().filter(|(f, _)| *f == at || !plotted.contains(f)).cloned().collect();
            let retarget: Pick = {
                let (trace, edit) = (trace.clone(), edit.clone());
                Rc::new(move |f, cx| {
                    let next = dokime_sdk::Trace {
                        y: trace.y.as_ref().map(|y| traces::retargeted(y, f)),
                        ..trace.clone()
                    };
                    edit(i, Some(next))(cx)
                })
            };
            let mut row = h_flex().gap_2().flex_wrap().min_h(crate::settings_page::row_height(cx)).child(picker(
                format!("trace-{i}").into(),
                label(&at),
                free,
                retarget,
            ));
            if axes {
                let right = trace.axis == dokime_sdk::TraceAxis::Right as i32;
                let (trace, edit) = (trace.clone(), edit.clone());
                row = row.child(
                    Button::new(("axis", i))
                        .disabled(saving)
                        .small()
                        .outline()
                        .min_h(crate::settings_page::control_height(cx))
                        .label(if right { "Right Axis" } else { "Left Axis" })
                        .on_click(move |_, _, cx| {
                            let axis = if right { dokime_sdk::TraceAxis::Left } else { dokime_sdk::TraceAxis::Right };
                            edit(i, Some(dokime_sdk::Trace { axis: axis as i32, ..trace.clone() }))(cx)
                        }),
                );
            }
            if coloring {
                let colour = trace.color.as_ref().and_then(traces::field).map(label).unwrap_or_else(|| "No Colour".into());
                let mut by = vec![(String::new(), "No Colour".to_owned())];
                by.extend(options.iter().cloned());
                let recolor: Pick = {
                    let (trace, edit) = (trace.clone(), edit.clone());
                    Rc::new(move |f, cx| edit(i, Some(traces::recolored(&trace, (!f.is_empty()).then_some(f))))(cx))
                };
                row = row.child(picker(format!("colour-{i}").into(), colour, by, recolor));
            }
            let remove = edit.clone();
            row.child(div().flex_1()).child(
                Button::new(("remove", i))
                    .small()
                    .ghost()
                    .icon(IconName::Delete)
                    .tooltip("Remove Trace")
                    .disabled(self.saving || shown.len() < 2)
                    .on_click(move |_, _, cx| remove(i, None)(cx)),
            )
        });
        let next = traces::added(&shown, &choices);
        let add = {
            let (this, shown) = (this.clone(), shown.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                if let Some(next) = next.clone() {
                    let mut traces = shown.clone();
                    traces.push(next);
                    let _ = this.update(cx, |this, cx| this.save(Some(traces), cx));
                }
            }
        };
        let mut actions = h_flex().gap_2().child(
            Button::new("add-trace")
                .small()
                .ghost()
                .icon(IconName::Plus)
                .label("Add Trace")
                .disabled(self.saving || traces::added(&shown, &choices).is_none())
                .on_click(add),
        );
        if !traces::same(&shown, &self.def.document_traces) {
            let this = this.clone();
            actions = actions.child(
                Button::new("reset-traces").small().ghost().icon(IconName::RotateCcw).label("Reset Traces").disabled(self.saving).on_click(
                    move |_, _, cx| {
                        let _ = this.update(cx, |this, cx| this.save(None, cx));
                    },
                ),
            );
        }
        let mut editor = v_flex().gap_1().children(rows).child(actions);
        if let Some(error) = self.error.clone() {
            editor = editor.child(div().text_sm().text_color(cx.theme().danger).child(error));
        }
        body = body.child(field(
            "Traces",
            "The values this plot draws. Saved with the run, so its report draws them too.",
            editor.into_any_element(),
        ));
        body
    }
}

#[derive(Default, Clone)]
struct Settings {
    /// The plot's own window, over the document's: `Some(None)` is the whole run.
    window: Option<Option<f64>>,
    /// The viewer's saved traces, shown until the document's own traces move on.
    traces: Option<Edit>,
}

/// Traces the viewer saved, with the document's traces they replaced. Once the document reads
/// anything else (this save, or another client's), the edit gives way to the document.
#[derive(Clone, Default)]
struct Edit {
    shown: Vec<dokime_sdk::Trace>,
    base: Vec<dokime_sdk::Trace>,
}

/// A part of a card, `height` tall, drawn from its cache where `cached` says that it still holds.
fn part<V: Render>(view: Entity<V>, height: Pixels, cached: bool) -> AnyElement {
    if cached {
        view.cached(StyleRefinement::default().w_full().h(height)).into_any_element()
    } else {
        div().w_full().h(height).child(view).into_any_element()
    }
}

/// A plot card's title and actions. A view of its own, so that a plot that moves does not lay the
/// buttons of every card out again.
#[derive(Clone, PartialEq)]
struct Toolbar {
    doc: WeakEntity<Document>,
    id: String,
    title: SharedString,
    /// The time window the viewer set for this plot alone.
    own: Option<Option<f64>>,
    original: DocumentPlotDefinition,
    target: Option<DocumentScope>,
    view: Option<Entity<PlotView>>,
    zoomed: bool,
}

impl Toolbar {
    /// The title's line, or the button that touch makes taller.
    fn height(cx: &App) -> Pixels {
        match cx.try_global::<Density>() {
            Some(Density::Touch) => crate::settings_page::control_height(cx),
            _ => (cx.theme().font_size * 1.125 * std::f32::consts::GOLDEN_RATIO).round(),
        }
    }
}

impl Render for Toolbar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut actions: Vec<(&'static str, IconName, Action)> = vec![];
        let Toolbar {
            doc,
            id,
            title,
            own,
            original,
            target,
            view,
            zoomed,
        } = self.clone();
        let key = id.clone();
        actions.push((
            "Plot Settings",
            IconName::Settings,
            Rc::new(move |window, cx| {
                let view = cx.new(|cx| PlotSettings::new(doc.clone(), key.clone(), original.clone(), target.clone(), cx));
                crate::components::dialog::Form {
                    title: "Plot Settings".into(),
                    body: Rc::new(move |_, _| view.clone().into_any_element()),
                    ..Default::default()
                }
                .open(window, cx);
            }),
        ));
        if let Some(view) = &view {
            if zoomed {
                let view = view.clone();
                actions.push(("Reset View", IconName::RotateCcw, Rc::new(move |_, cx| view.update(cx, |v, cx| v.reset(cx)))));
            }
            for (name, icon, save) in [("Copy Image", IconName::Copy, false), ("Save Image", IconName::Download, true)] {
                let (view, title) = (view.clone(), title.clone());
                actions.push((name, icon, Rc::new(move |_, cx| view.update(cx, |v, cx| v.export(save, title.to_string(), cx)))));
            }
        }
        // Title with its declared description muted beneath, like a section heading, then room
        // before the plot itself.
        let heading = div().flex_1().min_w_0().truncate().text_lg().child(title.clone()).test_text(title.clone());
        let mut toolbar = h_flex().items_center().gap_1().child(heading);
        if let Some(own) = own {
            // A plot that keeps its own window says so beside its title.
            toolbar = toolbar.child(
                div()
                    .id(SharedString::from(format!("own-window-{id}")))
                    .flex_none()
                    .px_2()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(match own {
                        Some(seconds) => format!("Last {}", window_label(Some(seconds))),
                        None => "Whole Run".to_owned(),
                    })
                    .tooltip(|w, cx| component::tooltip::Tooltip::new("This plot's own time window, set in Plot Settings").build(w, cx)),
            );
        }
        if matches!(cx.try_global::<Density>(), Some(Density::Touch)) {
            // Icons explain themselves only on hover, so touch gets one menu of named actions.
            toolbar = toolbar.child(
                Button::new(SharedString::from(format!("Plot Actions-{id}")))
                    .ghost()
                    .min_h(crate::settings_page::control_height(cx))
                    .icon(IconName::Ellipsis)
                    .accessibility_label("Plot Actions")
                    .dropdown_menu(move |mut menu, _, _| {
                        for (name, _, act) in &actions {
                            let act = act.clone();
                            menu = menu.item(crate::components::menu_item(*name).on_click(move |_, window, cx| act(window, cx)));
                        }
                        menu
                    }),
            );
        } else {
            for (name, icon, act) in actions {
                toolbar = toolbar.child(
                    Button::new(SharedString::from(format!("{name}-{id}")))
                        .small()
                        .ghost()
                        .icon(icon)
                        .tooltip(name)
                        .accessibility_label(name)
                        .on_click(move |_, window, cx| act(window, cx)),
                );
            }
        }
        toolbar.size_full()
    }
}

/// The plot's legend and statistics in one table: a row per trace with its colour, the values
/// under the cursor (or the locked cursor) and the whole run's statistics, updated live. A click
/// shows or hides the trace; a double click shows it alone.
struct Statistics {
    view: Entity<PlotView>,
    data: dokime_plots::legend::Statistics,
    /// What the table shows, with the hidden traces; a plot that only moves leaves it as it is.
    shown: Option<(dokime_plots::legend::Table, dokime_plots::view::Hidden)>,
    /// Whether the table is wider than its card, which gives it a scrollbar below.
    scrolls: bool,
}

impl Statistics {
    fn new(view: Entity<PlotView>, cx: &mut Context<Self>) -> Self {
        cx.observe(&view, |this, _, cx| this.update(cx)).detach();
        Self {
            view,
            data: Default::default(),
            shown: None,
            scrolls: false,
        }
    }

    fn update(&mut self, cx: &mut Context<Self>) {
        let view = self.view.read(cx);
        let table = view.readout().map(|readout| dokime_plots::legend::table(view.plot(), readout, &self.data));
        let shown = table.filter(|table| !table.rows.is_empty()).map(|table| (table, view.viewport().hidden));
        if self.shown != shown {
            self.shown = shown;
            cx.notify();
        }
    }

    /// The header and rows, with the frame around them and the scrollbar.
    fn height(&self, cx: &App) -> Pixels {
        let strip = if self.scrolls { crate::components::STRIP } else { px(0.) };
        self.shown
            .as_ref()
            .map_or(px(0.), |(table, _)| crate::settings_page::row_height(cx) * (table.rows.len() + 1) as f32 + px(2.) + strip)
    }
}

impl Render for Statistics {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::components::{Cell, Column, CompactTable, Row, Width};
        use dokime_presentation::quantity::Quantity;
        let Some((table, hidden)) = self.shown.clone() else { return div().into_any_element() };
        let mut width = 8.;
        let columns = std::iter::once("Trace")
            .chain(table.columns.iter().map(String::as_str))
            .map(|label| {
                let size = (label.len() as f32 * 0.55 + 1.5).max(6.);
                width += size;
                Column {
                    label: label.to_owned().into(),
                    width: if label == "Trace" { Width::Rest } else { Width::Rems(size) },
                }
            })
            .collect();
        let muted = cx.theme().muted_foreground;
        let rows = table
            .rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| {
                let off = hidden.contains(index);
                let color = if off { muted } else { super::hsla(row.color) };
                let name = h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().size(rems(0.6)).flex_none().rounded(px(2.)).bg(color))
                    .child(div().min_w_0().truncate().when(off, |d| d.text_color(muted)).child(row.label.clone().test_text(row.label)));
                let mut cells = vec![Cell::Element(name.into_any_element())];
                cells.extend(row.cells.into_iter().map(|v| Cell::Value(Quantity::new(v.text, &v.unit))));
                let view = self.view.clone();
                Row {
                    cells,
                    open: Some(Rc::new(move |_, cx: &mut App| view.update(cx, |v, cx| v.toggle_trace(index, cx)))),
                }
            })
            .collect();
        let table = CompactTable {
            id: "statistics-table".into(),
            selected: None,
            columns,
            rows,
        };
        let table = crate::components::WideTable {
            id: "statistics".into(),
            width: rems(width),
            table: table.render(cx).into_any_element(),
        };
        let (this, scrolls) = (cx.weak_entity(), self.scrolls);
        let measure = canvas(
            move |bounds, window, cx| {
                let now = window.rem_size() * width - bounds.size.width > px(0.5);
                if now != scrolls {
                    cx.defer(move |cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.scrolls = now;
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        );
        div().w_full().child(measure.absolute().w_full()).child(table).into_any_element()
    }
}

/// The plot's placeholder, centred over the panel and coloured by its state; over a drawn plot
/// (a later read failed) it is a quiet line at the bottom instead.
fn placeholder(label: Option<&str>, live: bool, drawn: bool, cx: &App) -> AnyElement {
    use crate::components::{Notice, notice};
    use dokime_presentation::plots::placeholder::{Placeholder, placeholder};
    let (state, text) = placeholder(label, live);
    let state = match state {
        Placeholder::Loading => Notice::Loading,
        Placeholder::Waiting => Notice::Waiting(text.into()),
        Placeholder::NoData => Notice::Empty(text.into()),
        Placeholder::Failed => Notice::Failed(text.into()),
    };
    if drawn {
        // A later read failed over a drawn plot: a quiet line at the bottom, not a cover.
        return div().absolute().bottom_0().left_0().right_0().child(notice(state, cx).py_1()).into_any_element();
    }
    div().absolute().inset_0().flex().items_center().child(notice(state, cx)).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{Document, DocumentPlotDefinition, Mode, PlotView, Theme, Viewport};
    use gpui_kit::{AppContext, ClipboardEntry, Context, Entity, IntoElement, Render, TestAppContext, Window};
    #[gpui_kit::test]
    fn narrow_plot_toolbar(cx: &mut TestAppContext) {
        use crate::document::tests::{act, open};
        use dokime_plots::{TimeSeries, Trace};
        use gpui_kit::{base::Root, px, size, test::TestWindowExt};
        struct Panel(Entity<Document>, DocumentPlotDefinition);
        impl Render for Panel {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |doc, cx| doc.panels.panel(&self.1, Some(("Signal", "")), None, true, cx))
            }
        }
        let (document, doc) = open(cx, String::new(), 340.);
        document.update(cx, |_, w, _| w.remove_window()).unwrap();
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
        let window = cx.open_window(size(px(340.), px(840.)), |w, cx| {
            let panel = cx.new(|cx| {
                cx.observe(&view, |_, _, cx| cx.notify()).detach();
                Panel(doc.clone(), def)
            });
            Root::new(panel, w, cx)
        });
        for _ in 0..3 {
            act(window, cx, |_, _| {});
        }
        act(window, cx, |w, cx| {
            w.click("Reset View-p", cx);
            w.click("Plot Settings-p", cx);
            w.click(("window", 2usize), cx);
        });
        assert_eq!(view.read_with(cx, |v, _| v.viewport.mode), Mode::Fit);
        assert_eq!(doc.read_with(cx, |d, _| d.panels.settings["p"].window), Some(Some(10.)));
        act(window, cx, |w, cx| w.press("escape", cx));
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
    fn a_card_redraws_its_title_and_table_only_when_they_change(cx: &mut TestAppContext) {
        use crate::{document::tests::open, settings_page::file::Density};
        use dokime_plots::{TimeSeries, Trace};
        use gpui_kit::{
            App, AvailableSpace, ParentElement, SharedString, Styled, WindowHandle,
            base::{Root, test_support::texts},
            canvas,
            component::{Theme as Look, ThemeMode, v_flex},
            px, size,
            test::TestWindowExt,
        };
        use std::{cell::RefCell, rc::Rc};

        /// The card, and how tall its title and table would be on their own beside how tall they are.
        struct Panel(Entity<Document>, DocumentPlotDefinition, SharedString, Rc<RefCell<[f32; 4]>>);
        impl Render for Panel {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let card = self.0.update(cx, |doc, cx| doc.panels.panel(&self.1, Some((&self.2, "")), None, true, cx));
                let (doc, heights) = (self.0.clone(), self.3.clone());
                let measure = canvas(
                    move |bounds, window, cx: &mut App| {
                        let panels = &doc.read(cx).panels;
                        let title = panels.toolbars.borrow()["p"].clone();
                        let Some(table) = panels.cards["p"].stats.clone() else { return };
                        let set = [super::Toolbar::height(cx), table.read(cx).height(cx)];
                        let space = size(AvailableSpace::Definite(bounds.size.width), AvailableSpace::MinContent);
                        let title = title.into_any_element().layout_as_root(space, window, cx).height;
                        let table = table.into_any_element().layout_as_root(space, window, cx).height;
                        *heights.borrow_mut() = [title, table, set[0], set[1]].map(f32::from);
                    },
                    |_, _, _, _| {},
                );
                v_flex().size_full().child(card).child(measure.w_full())
            }
        }
        let plot = |label: &str| {
            let trace = |label: &str| Trace {
                label: label.into(),
                x: vec![0., 1.].into(),
                y: vec![1., 2.].into(),
                ..Default::default()
            };
            TimeSeries {
                y: vec![trace(label), trace("Other")],
                ..Default::default()
            }
        };
        let (document, doc) = open(cx, String::new(), 340.);
        document.update(cx, |_, w, _| w.remove_window()).unwrap();
        let mut def = DocumentPlotDefinition::default();
        def.request.get_or_insert_default().plot_id = Some("p".into());
        doc.update(cx, |doc, cx| doc.panels.sample("p", plot("Current").into(), cx));
        let view = doc.read_with(cx, |doc, _| doc.panels.cards["p"].view.clone().unwrap());
        let heights = Rc::new(RefCell::new([0.; 4]));
        let mut panel = None;
        let window = cx.open_window(size(px(2800.), px(840.)), |w, cx| {
            let card = cx.new(|cx| {
                cx.observe(&doc, |_, _, cx| cx.notify()).detach();
                Panel(doc.clone(), def, "Signal".into(), heights.clone())
            });
            panel = Some(card.clone());
            Root::new(card, w, cx)
        });
        let panel = panel.unwrap();
        // The text that the frames after a change draw anew. Unlike `act`, they reuse what they can.
        let drawn = |cx: &mut TestAppContext, window: WindowHandle<Root>, change: &dyn Fn(&mut Window, &mut App)| {
            let mut drawn = Vec::new();
            cx.update_window(window.into(), |_, w, cx| change(w, cx)).unwrap();
            for _ in 0..4 {
                cx.run_until_parked();
                cx.update_window(window.into(), |_, w, cx| {
                    drawn.extend(texts(w).iter().map(|text| text.text().to_owned()));
                    w.simulate_next_frame(cx);
                })
                .unwrap();
            }
            let has = |text: &str| drawn.iter().any(|drawn| drawn == text);
            (has("Signal") || has("Renamed"), has("Other"), has("Voltage"))
        };
        drawn(cx, window, &|_, _| {});
        assert_eq!(drawn(cx, window, &|_, cx| view.update(cx, |_, cx| cx.notify())), (false, false, false), "at rest");

        let sample = |_: &mut Window, cx: &mut App| doc.update(cx, |doc, cx| doc.panels.sample("p", plot("Voltage").into(), cx));
        assert_eq!(drawn(cx, window, &sample), (false, true, true), "data");
        assert_eq!(drawn(cx, window, &|_, cx| view.update(cx, |v, cx| v.toggle_trace(0, cx))), (false, true, true), "selection");
        let zoom = |_: &mut Window, cx: &mut App| view.update(cx, |v, cx| v.pan(0.1, 0., cx));
        assert!(drawn(cx, window, &zoom).0, "zoom");
        let rename = |_: &mut Window, cx: &mut App| {
            panel.update(cx, |panel, cx| {
                panel.2 = "Renamed".into();
                cx.notify();
            })
        };
        assert_eq!(drawn(cx, window, &rename), (true, false, false), "title");
        // The frame after a change is the one that fills the cache.
        drawn(cx, window, &|_, cx| view.update(cx, |_, cx| cx.notify()));
        let advance = |_: &mut Window, cx: &mut App| {
            panel.update(cx, |panel, cx| {
                panel.1.request.as_mut().unwrap().at = Some(Default::default());
                cx.notify();
            })
        };
        assert_eq!(drawn(cx, window, &advance), (false, false, false), "a run that moves on");
        // The button that opened Plot Settings has the focus again once that has changed the card.
        for _ in 0..9 {
            cx.update_window(window.into(), |_, w, cx| w.press("tab", cx)).unwrap();
            cx.run_until_parked();
            if cx.update_window(window.into(), |_, w, _| w.find("Plot Settings-p").focused()).unwrap() == Some(true) {
                break;
            }
        }
        let own = |_: &mut Window, cx: &mut App| {
            doc.update(cx, |doc, cx| {
                doc.panels.settings.entry("p".into()).or_default().window = Some(Some(10.));
                cx.notify();
            })
        };
        assert_eq!(drawn(cx, window, &own), (true, false, false), "own window");
        assert_eq!(cx.update_window(window.into(), |_, w, _| w.find("Plot Settings-p").focused()).unwrap(), Some(true));
        let read_aloud = |_: &mut Window, cx: &mut App| {
            doc.update(cx, |doc, cx| {
                doc.panels.read_aloud = !doc.panels.read_aloud;
                cx.notify();
            })
        };
        assert_eq!(drawn(cx, window, &read_aloud), (true, true, true), "assistive technology");
        drawn(cx, window, &read_aloud);
        assert_eq!(drawn(cx, window, &|w, cx| Look::change(ThemeMode::Dark, Some(w), cx)), (true, true, true), "theme");
        for density in [Density::Compact, Density::Touch] {
            for font in [10.4, 13., 15., 17., 34.] {
                let resize = |_: &mut Window, cx: &mut App| {
                    cx.set_global(density);
                    Look::update(cx, |theme| theme.font_size = px(font));
                };
                assert_eq!(drawn(cx, window, &resize), (true, true, true), "text size");
                let [title, table, title_set, table_set] = *heights.borrow();
                assert!((title - title_set).abs() < 1. && (table - table_set).abs() < 1., "{density:?} {font}: {:?}", heights.borrow());
            }
        }
        drawn(cx, window, &|_, cx| Look::update(cx, |theme| theme.font_size = px(15.)));
        cx.simulate_window_resize(window.into(), size(px(2700.), px(840.)));
        assert_eq!(drawn(cx, window, &|_, _| {}), (true, true, true), "width");
        // A card too narrow for its table makes room for the scrollbar, and takes it back.
        let mut tall = Vec::new();
        for width in [2700., 200., 2700.] {
            cx.simulate_window_resize(window.into(), size(px(width), px(840.)));
            drawn(cx, window, &|_, _| {});
            let [_, table, _, table_set] = *heights.borrow();
            assert!((table - table_set).abs() < 1., "{width}: {:?}", heights.borrow());
            tall.push(table_set);
        }
        assert!(tall[1] > tall[0] && tall[0] == tall[2], "{tall:?}");
    }

    /// A spinner draws the whole window in every frame, on screen or not.
    #[gpui_kit::test]
    fn a_plot_too_far_away_to_load_asks_for_no_frames(cx: &mut TestAppContext) {
        use crate::document::tests::{act, open};
        use dokime_plots::{TimeSeries, Trace};
        use gpui_kit::{
            InteractiveElement, ParentElement, ScrollDelta, StatefulInteractiveElement, Styled, Task,
            base::Root,
            component::v_flex,
            div, point, px,
            test::{TestSupportExt, TestWindowExt},
        };

        struct Report(Entity<Document>);
        impl Render for Report {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |doc, cx| {
                    doc.panels.track(w, cx, |definition, tx, _| {
                        // The far one never gets an answer.
                        if definition.request.unwrap().plot_id() == "Far" {
                            return Task::ready(());
                        }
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
                        Task::ready(())
                    });
                    let mut panel = |name: &str| {
                        let mut def = DocumentPlotDefinition::default();
                        def.request.get_or_insert_default().plot_id = Some(name.into());
                        doc.panels.panel(&def, Some((name, "")), None, false, cx).flex_shrink_0()
                    };
                    v_flex()
                        .id("story")
                        .size_full()
                        .overflow_y_scroll()
                        .test_support()
                        .child(panel("Near"))
                        .child(div().h(px(6000.)).flex_shrink_0())
                        .child(panel("Far"))
                })
            }
        }
        let (window, doc) = open(cx, String::new(), 420.);
        window
            .update(cx, |root, w, cx| {
                let report = cx.new(|cx| {
                    cx.observe(&doc, |_, _, cx| cx.notify()).detach();
                    Report(doc.clone())
                });
                *root = Root::new(report, w, cx);
                cx.notify();
            })
            .unwrap();
        // Draws only what asks for it, and returns how much still does in the end.
        let settle = |cx: &mut TestAppContext| {
            let mut asked = 0;
            for _ in 0..20 {
                asked = cx.update_window(window.into(), |_, w, cx| w.simulate_next_frame(cx)).unwrap();
                cx.run_until_parked();
            }
            asked
        };
        assert_eq!(settle(cx), 0);
        doc.read_with(cx, |doc, _| assert!(doc.panels.cards["Near"].view.is_some() && doc.panels.cards["Far"].watch.is_none()));
        act(window, cx, |w, cx| w.scroll("story", ScrollDelta::Pixels(point(px(0.), px(-6000.))), cx));
        assert!(settle(cx) > 0, "a plot on screen shows that it loads");
    }

    #[gpui_kit::test]
    fn plots_on_one_clock_lock_their_cursors_together(cx: &mut TestAppContext) {
        use crate::document::tests::{act, open};
        use dokime_plots::{TimeAxis, TimeSeries, Trace};
        use gpui_kit::{
            MouseButton, MouseDownEvent, ParentElement, PlatformInput, Styled, Task, base::Root, component::v_flex, test::TestWindowExt,
        };

        struct Report(Entity<Document>);
        impl Render for Report {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.update(cx, |doc, cx| {
                    let mut panel = |name: &str| {
                        let mut def = DocumentPlotDefinition::default();
                        def.request.get_or_insert_default().plot_id = Some(name.into());
                        doc.panels.panel(&def, Some((name, "")), None, true, cx).flex_shrink_0()
                    };
                    // The window shows the first two at most.
                    v_flex().size_full().children(["Near", "Next", "Other Clock", "Far", "Late"].map(&mut panel))
                })
            }
        }
        // A minute of a signal, up to `end`.
        let page = |end: f64, epoch_offset: f64| {
            let x: Vec<f64> = (0..=60).map(|n| end - 60. + f64::from(n)).collect();
            let mut plot = TimeSeries {
                y: vec![Trace {
                    y: x.clone().into(),
                    x: x.into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            plot.axes.time_origin = Some(TimeAxis { zero: 0., epoch_offset });
            plot
        };
        let (window, doc) = open(cx, String::new(), 420.);
        let feed = |cx: &mut TestAppContext, name: &str, end: f64| {
            let epoch = if name == "Other Clock" { 5. } else { 0. };
            doc.update(cx, |doc, cx| {
                doc.panels.live = true;
                let mut definition = DocumentPlotDefinition::default();
                definition.request.get_or_insert_default().window_s = Some(60.);
                let watch = super::Watch {
                    definition,
                    _worker: Task::ready(()),
                    _delivery: Task::ready(()),
                };
                doc.panels.cards.entry(name.into()).or_default().watch = Some(watch);
                doc.panels.sample(name, page(end, epoch).into(), cx);
            });
        };
        let first = ["Near", "Next", "Other Clock", "Far"];
        first.iter().for_each(|name| feed(cx, name, 60.));
        window
            .update(cx, |root, w, cx| {
                let report = cx.new(|cx| {
                    cx.observe(&doc, |_, _, cx| cx.notify()).detach();
                    Report(doc.clone())
                });
                *root = Root::new(report, w, cx);
                cx.notify();
            })
            .unwrap();
        let settle = |cx: &mut TestAppContext| {
            for _ in 0..6 {
                act(window, cx, |w, cx| {
                    w.simulate_next_frame(cx);
                });
            }
        };
        settle(cx);
        let view = |cx: &mut TestAppContext, name: &str| doc.read_with(cx, |doc, _| doc.panels.cards[name].view.clone().unwrap());
        let locks = |cx: &mut TestAppContext| -> Vec<Option<f64>> {
            let names = ["Near", "Next", "Far", "Other Clock"];
            names.iter().map(|name| view(cx, name).read_with(cx, |view, _| view.locked.map(|(x, _)| x))).collect()
        };
        let click = |cx: &mut TestAppContext, name: &str| {
            let center = view(cx, name).read_with(cx, |view, _| view.area.center());
            act(window, cx, |w, cx| w.drag(center, center, cx));
            settle(cx);
        };

        click(cx, "Near");
        let at = locks(cx)[0];
        assert!(at.is_some_and(|x| (x - 30.).abs() < 1.), "{at:?}");
        assert_eq!(locks(cx), [at, at, at, None]);

        // All of them stand still at that time while samples come in, and one that loads joins them.
        first.iter().for_each(|name| feed(cx, name, 100.));
        feed(cx, "Late", 80.);
        settle(cx);
        for name in ["Next", "Far", "Late"] {
            view(cx, name).read_with(cx, |view, _| {
                assert_eq!(view.locked, at.map(|x| (x, None)), "{name}");
                assert!(view.stands(), "{name}: {:?}", view.viewport);
            });
        }
        // One that no longer holds the time moves on, without the cursor.
        doc.update(cx, |doc, _| doc.panels.cards.remove("Late"));
        feed(cx, "Late", 200.);
        view(cx, "Late").read_with(cx, |view, _| assert!(view.locked.is_some() && !view.stands()));

        // A click on any of them releases them all.
        click(cx, "Next");
        assert_eq!(locks(cx), [None; 4]);
        view(cx, "Far").read_with(cx, |view, _| assert!(view.newest.is_none()));

        // So does a reset, as by a double click, whose first click locks them.
        click(cx, "Next");
        assert!(locks(cx)[..3].iter().all(Option::is_some));
        let position = view(cx, "Next").read_with(cx, |view, _| view.area.center());
        act(window, cx, |w, cx| {
            let event = MouseDownEvent {
                position,
                button: MouseButton::Left,
                click_count: 2,
                ..Default::default()
            };
            w.dispatch_event(PlatformInput::MouseDown(event), cx);
        });
        assert_eq!(locks(cx), [None; 4]);

        // Without a time window a plot shows the whole run, which it glides along until that ends.
        doc.update(cx, |doc, cx| {
            let watch = doc.panels.cards.get_mut("Near").and_then(|card| card.watch.as_mut()).unwrap();
            watch.definition.request.as_mut().unwrap().window_s = None;
            doc.panels.sample("Near", page(160., 0.).into(), cx);
        });
        view(cx, "Near").read_with(cx, |view, _| assert!(view.glide.is_some_and(|glide| glide.whole())));
        act(window, cx, |w, cx| doc.update(cx, |doc, cx| doc.panels.begin(None, false, w, cx)));
        view(cx, "Near").read_with(cx, |view, _| assert!(view.window.is_none() && view.glide.is_none()));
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
                        doc.panels.panel(&def, Some((name, "")), None, true, cx).flex_shrink_0()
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
        // A middle-button drag pans the plot inside the scrolling document.
        act(window, cx, |w, cx| {
            use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};
            let (from, to) = (point(px(200.), px(150.)), point(px(120.), px(150.)));
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: from,
                    button: MouseButton::Middle,
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: to,
                    pressed_button: Some(MouseButton::Middle),
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: to,
                    button: MouseButton::Middle,
                    ..Default::default()
                }),
                cx,
            );
            assert!(view.read(cx).viewport().x.min > zoom.x.min, "a middle-button drag pans");
        });
    }
}
