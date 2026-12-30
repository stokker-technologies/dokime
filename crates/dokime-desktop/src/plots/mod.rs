// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Paints scenes in GPUI and turns the pointer into viewport changes.
//!
//! Lines and fills go through GPUI's path tessellation, text through its shaper, and rasters
//! upload once as textures and stay cached while the frame reuses them.

mod playback;

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use gpui_kit::{
    App, AppContext, Bounds, Context, Corners, CursorStyle, DispatchPhase, Entity, EntityId, EventEmitter, Hitbox, HitboxBehavior,
    HitboxId, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Point,
    Render, RenderImage, Rgba, ScrollEvent, SharedString, Styled, TextAlign, TextRun, WeakEntity, Window, WindowId, canvas, div, fill,
    point, px, size,
};

use dokime_plots::color::{Color, Theme};
use dokime_plots::glide::{Glide, Pace};
use dokime_plots::model::{Plot, TimeSeries};
use dokime_plots::raster::Raster;
use dokime_plots::scene::{self, Align, Cache, Primitive, Rect, Scene};
use dokime_plots::view::{Hidden, Lag, Range, Viewport};

#[derive(Clone, Debug)]
pub enum PlotEvent {
    /// None restores the owner's live window.
    WindowChanged(Option<Range>),
    HiddenChanged(Box<Hidden>),
    /// The time a click locked the cursor at, or its release; for the other plots on this clock.
    Locked(Option<f64>),
}
impl EventEmitter<PlotEvent> for PlotView {}

#[derive(Clone, Copy)]
struct Drag {
    start: Point<Pixels>,
    button: MouseButton,
    pan: bool,
}

/// Seconds on the clock every glide reads.
fn now(cx: &App) -> f64 {
    let now = cx.background_executor().now();
    // A test's clock may start before the epoch.
    now.saturating_duration_since(*EPOCH).as_secs_f64() - EPOCH.saturating_duration_since(now).as_secs_f64()
}

fn position(p: Point<Pixels>) -> [f32; 2] {
    [p.x.into(), p.y.into()]
}

fn rect(area: Bounds<Pixels>) -> Rect {
    Rect {
        x: area.left().into(),
        y: area.top().into(),
        w: area.size.width.into(),
        h: area.size.height.into(),
    }
}

static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);

/// The plots of each window that wait for its next beat, so that they all move in the same frame.
#[derive(Default)]
struct Beats(HashMap<WindowId, Beat>);

#[derive(Default)]
struct Beat {
    pace: Pace,
    waiting: Vec<(WeakEntity<PlotView>, Bounds<Pixels>)>,
    /// The plot the pointer was last in, whose time there the others on its clock show too.
    pointed: Option<WeakEntity<PlotView>>,
}

impl gpui_kit::Global for Beats {}

impl Beats {
    fn of<'a>(window: &Window, cx: &'a mut App) -> &'a mut Beat {
        cx.default_global::<Beats>().0.entry(window.window_handle().window_id()).or_default()
    }

    /// Has `view` look at its glide again on the window's next frame, which costs no redraw.
    fn wait(view: WeakEntity<PlotView>, bounds: Bounds<Pixels>, window: &Window, cx: &mut App) {
        let waiting = &mut Beats::of(window, cx).waiting;
        waiting.push((view, bounds));
        if waiting.len() == 1 {
            window.on_next_frame(move |window, cx| {
                let now = now(cx);
                let Beat { pace, waiting, .. } = Beats::of(window, cx);
                let (beat, waiting) = (pace.beat(now).then_some(now), std::mem::take(waiting));
                // All of them move before any is laid out, so that a cursor they share is at one time.
                for (view, bounds) in &waiting {
                    let _ = view.update(cx, |view, cx| {
                        view.waiting = false;
                        view.glide(*bounds, beat, window, cx);
                    });
                }
                for (view, bounds) in waiting {
                    let _ = view.update(cx, |view, cx| view.build(bounds, window, cx));
                }
            });
        }
    }
}

/// Frames whose timings the statistics keep.
const SAMPLES: usize = 600;

#[derive(Clone, Copy, PartialEq)]
struct SceneKey {
    revision: u64,
    viewport: Viewport,
    size: [f32; 2],
    scale: f32,
    zoom: f32,
    hover: Option<[f32; 2]>,
    lag: Option<u64>,
    playback: Option<usize>,
}

/// A plot in a GPUI window: it owns the viewport, so data revisions never move a view the
/// viewer holds.
pub struct PlotView {
    plot: Plot,
    card: bool,
    playback: playback::Playback,
    viewport: Viewport,
    /// The seconds a live plot shows, infinite for the whole run; `None` once it has ended.
    window: Option<f64>,
    glide: Option<Glide>,
    /// The beat the glide last moved the view on.
    moved: f64,
    /// Whether the glide waits for the next beat.
    waiting: bool,
    /// A beat that came while a scene was being laid out, for the next frame to take.
    missed: Option<f64>,
    theme: Theme,
    lag: Lag,
    cache: Cache,
    revision: u64,
    building: bool,
    prepared: Option<(SceneKey, Arc<Scene>)>,
    /// The textures of the rasters the last frame painted, by raster.
    images: HashMap<usize, (Arc<Raster>, Arc<RenderImage>)>,
    /// Textures no frame uses any more, released at the next paint.
    released: Vec<Arc<RenderImage>>,
    drag: Option<Drag>,
    activation: Option<gpui_kit::Subscription>,
    legend: Vec<(Bounds<Pixels>, usize)>,
    /// The hitbox the pointer is in, if it is in the plot's.
    hovered: Option<HitboxId>,
    /// Whether the window had the pointer at this plot's last pointer event.
    window_hovered: bool,
    /// A cursor a click locked in place, in data coordinates; another click releases it. One locked
    /// in another plot has only a time.
    locked: Option<(f64, Option<f64>)>,
    /// The newest page while a locked view keeps older samples in `plot`.
    newest: Option<Plot>,
    /// The plot area of the last frame, in window coordinates.
    area: Bounds<Pixels>,
    stats: FrameStats,
}

impl PlotView {
    pub fn new(plot: Plot, viewport: Viewport, theme: Theme) -> PlotView {
        PlotView {
            card: false,
            plot,
            playback: Default::default(),
            viewport,
            window: None,
            glide: None,
            moved: 0.0,
            waiting: false,
            missed: None,
            theme,
            lag: Lag::default(),
            cache: Cache::default(),
            revision: 0,
            building: false,
            prepared: None,
            images: HashMap::new(),
            released: Vec::new(),
            drag: None,
            activation: None,
            legend: Vec::new(),
            hovered: None,
            window_hovered: false,
            locked: None,
            newest: None,
            area: Bounds::default(),
            stats: FrameStats::default(),
        }
    }

    /// Takes a new revision of the plot's data; the viewport follows it only while it fits or follows.
    pub fn set_plot(&mut self, plot: Plot, cx: &mut Context<Self>) {
        if !matches!(plot, Plot::Xy(_)) {
            self.playback = Default::default();
        }
        self.revision += 1;
        let older = std::mem::replace(&mut self.plot, plot);
        self.follow(&older, cx);
        if self.playback.held.is_none() {
            cx.notify();
        }
    }

    /// Shows the last `window` seconds of a run that is still taking samples, or all of it where
    /// that is infinite, gliding between pages. `None` shows all of the data, at once.
    pub fn set_window(&mut self, window: Option<f64>, cx: &mut Context<Self>) {
        if self.window == window {
            return;
        }
        self.window = window;
        let stands = self.stands();
        match (window, &mut self.glide) {
            (Some(span), Some(glide)) if span.is_finite() && !glide.whole() => glide.span = span,
            // It still looks after the samples a locked view shows, until that is unlocked.
            (None, Some(_)) if stands => {}
            _ => self.glide = self.start(cx),
        }
        cx.notify();
    }

    /// For when the pages that follow hold other traces, which share no samples with these. A locked
    /// cursor keeps its time, which the other plots show too.
    pub fn restart(&mut self) {
        self.locked = self.locked.map(|(x, _)| (x, None));
        self.viewport.live = None;
        self.newest = None;
        self.glide = None;
    }

    /// A glide at rest on the current plot, unless the view is not a live one.
    fn start(&self, cx: &App) -> Option<Glide> {
        let Plot::TimeSeries(plot) = &self.plot else { return None };
        let span = self.window.filter(|_| !self.viewport.holds_x() && !cx.reduce_motion() && !plot.axes.log_x)?;
        Some(Glide::new(span, plot.extent_x()?, now(cx)))
    }

    /// Lets the glide take in the plot that replaced `older`.
    fn follow(&mut self, older: &Plot, cx: &App) {
        if let (Plot::TimeSeries(plot), Plot::TimeSeries(older)) = (&mut self.plot, older) {
            plot.count_on(older);
        }
        let started = self.start(cx);
        let stands = self.stands();
        self.newest = (stands && self.glide.is_some()).then(|| self.plot.clone());
        // On its way to a locked time, no line crosses samples it never received.
        let apart =
            |plot: &TimeSeries, older: &TimeSeries| plot.extent_x().zip(older.extent_x()).is_some_and(|(new, old)| new.min > old.max);
        if let (Some(glide), Plot::TimeSeries(plot), Plot::TimeSeries(older)) = (&mut self.glide, &mut self.plot, older)
            && (started.is_some() || stands)
            && (stands || self.locked.is_none() || !apart(plot, older))
            && let Some(data) = plot.extent_x()
        {
            glide.arrive(data, now(cx));
            glide.keep(plot, older, self.viewport.live.filter(|_| stands));
        } else {
            self.glide = started;
        }
    }

    /// Whether a live view stands still to show the time its cursor is locked at. One without that
    /// time, which may have left before the lock, moves on, and so does one of a whole run, which
    /// never loses it.
    fn stands(&self) -> bool {
        let shows = |(x, _)| self.viewport.live.is_some_and(|live| live.contains(x));
        !self.viewport.holds_x() && self.glide.is_some_and(|glide| !glide.whole()) && self.locked.is_some_and(shows)
    }

    /// Locks the cursor at the time it was locked at in another plot, or releases it as there.
    fn lock_with(&mut self, at: Option<f64>, cx: &mut Context<Self>) {
        match at {
            Some(x) if self.locked.is_none_or(|(own, _)| own != x) => {
                self.locked = Some((x, None));
                // Off screen, the view is still where it was last drawn.
                if !self.viewport.holds_x()
                    && !self.stands()
                    && let Some(glide) = &mut self.glide
                {
                    glide.advance(now(cx));
                    self.viewport.live = Some(glide.range());
                }
            }
            None if self.locked.is_some() => self.unlock(cx),
            _ => return,
        }
        cx.notify();
    }

    /// Unlocks this plot and those that share its cursor.
    fn release(&mut self, cx: &mut Context<Self>) {
        if self.locked.is_some() {
            cx.emit(PlotEvent::Locked(None));
        }
        self.unlock(cx);
    }

    /// Lets go of a locked cursor, and resumes on the newest page.
    fn unlock(&mut self, cx: &App) {
        self.locked = None;
        if let Some(plot) = self.newest.take() {
            self.plot = plot;
            self.revision += 1;
            self.glide = self.start(cx);
        } else if self.window.is_none() {
            self.glide = None;
        }
    }

    /// Moves the view with the glide on the shared beat, once that shifts it by a device pixel.
    fn glide(&mut self, bounds: Bounds<Pixels>, beat: Option<f64>, window: &Window, cx: &mut Context<Self>) {
        let beat = beat.or(self.missed.take());
        if self.stands() || self.viewport.holds_x() {
            return;
        }
        if self.building {
            self.missed = beat;
            if beat.is_none() && self.glide.is_some() {
                self.wait(bounds, window, cx);
            }
            return;
        }
        let Some(glide) = &mut self.glide else {
            self.viewport.live = None;
            return;
        };
        let now = now(cx);
        glide.advance(now);
        let (range, rests, whole) = (glide.range(), glide.rests(), glide.whole());
        if self.viewport.live == Some(range) && rests {
            return;
        }
        let width = f64::from(f32::from(self.area.size.width) * window.scale_factor()).max(1.0);
        let pixel = range.span() / width;
        // The scale of a whole run changes with every move, so those move by a fraction of a pixel that
        // holds until the run has doubled.
        let pixel = if whole { pixel.log2().floor().exp2() } else { pixel };
        // Plots on one time scale take their pixels together, except to close a distance.
        let due = |shown: Range| {
            let widens = whole && range.min != shown.min;
            beat.is_some_and(|beat| {
                rests || widens || (beat / pixel).floor() != (self.moved / pixel).floor() || range.max - shown.max > 2.0 * pixel
            })
        };
        if self.viewport.live != Some(range) && self.viewport.live.is_none_or(due) {
            // The scene this starts repaints the plot, which moves it on for as long as it is on screen.
            self.moved = beat.unwrap_or(now);
            self.viewport.live = Some(range);
        } else {
            self.wait(bounds, window, cx);
        }
    }

    fn wait(&mut self, bounds: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        if !std::mem::replace(&mut self.waiting, true) {
            Beats::wait(cx.weak_entity(), bounds, window, cx);
        }
    }

    /// For when the series themselves change: shows every series again, since hidden indices would
    /// land on other series (or hide the last one with no legend left to bring it back), and leaves
    /// playback, so the new series draw rather than the frame held from before.
    pub fn traces_changed(&mut self, cx: &mut Context<Self>) {
        self.viewport.hidden = Default::default();
        self.playback = Default::default();
        cx.emit(PlotEvent::HiddenChanged(Box::new(self.viewport.hidden)));
        cx.notify();
    }

    /// Takes the latest report of how far the plot trails its sources, `None` while it keeps up.
    pub fn set_behind(&mut self, behind: Option<Duration>, cx: &mut Context<Self>) {
        let before = self.lag.shown();
        if self.lag.observe(behind, Instant::now()) != before {
            cx.notify();
        }
    }

    /// Pans by fractions of the plot area, as a drag right and down would.
    pub fn pan(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        let old = self.viewport;
        self.viewport.pan(dx, dy);
        self.report(old, cx);
        cx.notify();
    }

    pub fn plot(&self) -> &Plot {
        self.playback.held.as_ref().unwrap_or(&self.plot)
    }

    pub fn viewport(&self) -> Viewport {
        self.viewport
    }

    /// What the last frame's cursor reads: the traces with their colours and hovered values.
    pub fn readout(&self) -> Option<&dokime_plots::scene::Readout> {
        self.prepared.as_ref().map(|(_, scene)| &scene.readout)
    }

    /// Shows or hides one trace, as a click on its legend entry does.
    pub fn toggle_trace(&mut self, key: usize, cx: &mut Context<Self>) {
        self.viewport.hidden.toggle(key);
        cx.emit(PlotEvent::HiddenChanged(Box::new(self.viewport.hidden)));
        cx.notify();
    }

    pub fn stats(&self) -> &FrameStats {
        &self.stats
    }

    /// Forgets the frame timings, to measure a fresh stretch.
    pub fn clear_stats(&mut self) {
        self.stats = FrameStats::default();
    }

    /// Whether the pointer has left the window since this plot's last pointer event. Windows only
    /// redraws the window then, without an exit event, and again when the pointer is back.
    fn left(&self, window: &Window) -> bool {
        self.window_hovered && !window.is_window_hovered()
    }

    /// The time under the pointer in another plot on this one's clock, and whether it moves on.
    fn linked(&self, this: EntityId, window: &Window, cx: &App) -> Option<(f64, bool)> {
        let clock = self.plot.clock()?;
        let beat = cx.try_global::<Beats>()?.0.get(&window.window_handle().window_id())?;
        let source = beat.pointed.as_ref()?.upgrade().filter(|source| source.entity_id() != this)?;
        let source = source.read(cx);
        // The window forgets the hitbox of a plot that it no longer draws.
        let hovered = !source.left(window) && source.hovered.is_some_and(|hitbox| hitbox.should_handle_scroll(window));
        let x = rect(source.area).cursor_x(source.viewport.next_x(), position(window.mouse_position()))?;
        (hovered && source.plot.clock() == Some(clock)).then_some((x, source.moves()))
    }

    /// Whether the glide has yet to show the newest sample.
    fn moves(&self) -> bool {
        let ahead = |glide: Glide| !glide.rests() || self.viewport.live != Some(glide.range());
        !self.stands() && !self.viewport.holds_x() && self.glide.is_some_and(ahead)
    }

    /// Whether the scene shows the cursor where it no longer is.
    fn outdated(&self, this: EntityId, bounds: Bounds<Pixels>, window: &Window, cx: &App) -> bool {
        let linked = self.linked(this, window, cx).map(|(x, _)| x);
        self.prepared.as_ref().is_some_and(|(key, _)| key.hover != self.cursor(bounds, linked, window))
    }

    /// Where the plot shows a cursor: its locked one, else the pointer, else that of another plot.
    fn cursor(&self, bounds: Bounds<Pixels>, linked: Option<f64>, window: &Window) -> Option<[f32; 2]> {
        // Where the scene will show a time, so that a cursor there does not lay out each move twice.
        let across = |x| {
            let fraction = self.viewport.next_x().fraction(x) as f32;
            f32::from(self.area.left() - bounds.left()) + fraction * f32::from(self.area.size.width)
        };
        let pointer = window.mouse_position();
        let down = |y| {
            let fraction = 1. - self.viewport.y.fraction(y) as f32;
            f32::from(self.area.top() - bounds.top()) + fraction * f32::from(self.area.size.height)
        };
        if let Some((x, y)) = self.locked {
            Some([across(x), y.map_or(0., down)])
        } else if self.hovered.is_some() && !self.left(window) && self.drag.is_none() && bounds.contains(&pointer) {
            Some(position(pointer - bounds.origin))
        } else {
            linked.map(|x| [across(x), 0.])
        }
    }

    /// Starts laying out a scene unless the last one still holds.
    fn build(&mut self, bounds: Bounds<Pixels>, window: &Window, cx: &mut Context<Self>) {
        // What the viewer changes while it is locked, by zooming or hiding traces, still fits y anew.
        // A scene on its way is of the view as it was, so this waits for it.
        if !self.building {
            let shown = self.prepared.as_ref().map(|(key, _)| (key.viewport.live, key.viewport.hidden));
            self.viewport.still = shown.filter(|_| self.stands());
        }
        let linked = self.linked(cx.entity_id(), window, cx);
        let key = SceneKey {
            revision: self.revision,
            viewport: self.viewport,
            size: [bounds.size.width.into(), bounds.size.height.into()],
            scale: window.scale_factor(),
            zoom: crate::settings_page::plot_zoom(cx),
            hover: self.cursor(bounds, linked.map(|(x, _)| x), window),
            lag: self.lag.shown(),
            playback: match &self.playback.held {
                Some(Plot::Xy(p)) => p.shown_until,
                _ => None,
            },
        };
        if !self.building && self.prepared.as_ref().is_none_or(|(previous, _)| previous != &key) {
            self.building = true;
            let mut plot = self.plot().clone();
            if self.card {
                plot.title_mut().clear();
            }
            let theme = self.theme.clone();
            let mut cache = std::mem::take(&mut self.cache);
            let work = cx.background_spawn(async move {
                let started = Instant::now();
                let mut viewport = key.viewport;
                cache.local_time = Some(|ms, date| {
                    chrono::DateTime::from_timestamp_millis(ms)
                        .map(|t| {
                            t.with_timezone(&chrono::Local).format(if date { "%Y-%m-%d %H:%M:%S%.3f" } else { "%H:%M:%S%.3f" }).to_string()
                        })
                        .unwrap_or_default()
                });
                let scene = scene::build(scene::Frame {
                    plot: &plot,
                    viewport: &mut viewport,
                    size: key.size,
                    scale: key.scale,
                    theme: &theme,
                    zoom: key.zoom,
                    hover: key.hover,
                    lag: key.lag,
                    cache: &mut cache,
                });
                (viewport, cache, Arc::new(scene), started.elapsed())
            });
            let handle = window.window_handle();
            cx.spawn(async move |view, cx| {
                let (viewport, cache, scene, elapsed) = work.await;
                let _ = handle.update(cx, |_, window, _| {
                    window.on_next_frame(move |_, cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.building = false;
                            this.cache = cache;
                            this.stats.build.push(elapsed);
                            // A gesture during the build takes precedence over automatic fitting.
                            if this.viewport == key.viewport {
                                this.viewport = viewport;
                                this.prepared = Some((SceneKey { viewport, ..key }, scene));
                            }
                            cx.notify();
                        });
                    })
                });
            })
            .detach();
        } else if !self.building && self.locked.is_none() && linked.is_some_and(|(_, moves)| moves) {
            // The other plot's time moves on, also where this one stands still.
            self.wait(bounds, window, cx);
        }
    }

    fn prepare(
        &mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>,
    ) -> Option<(Arc<Scene>, Vec<Arc<RenderImage>>)> {
        self.glide(bounds, None, window, cx);
        self.build(bounds, window, cx);
        let scene = self.prepared.as_ref()?.1.clone();
        self.legend = scene
            .legend
            .iter()
            .map(|(rect, key)| {
                (
                    Bounds {
                        origin: bounds.origin + point(px(rect.x), px(rect.y)),
                        size: size(px(rect.w), px(rect.h)),
                    },
                    *key,
                )
            })
            .collect();
        let area = scene.area;
        self.area = Bounds {
            origin: bounds.origin + point(px(area.x), px(area.y)),
            size: size(px(area.w), px(area.h)),
        };
        let images = self.textures(&scene);
        Some((scene, images))
    }

    /// The texture of each raster in the scene, converting only rasters new to this frame.
    fn textures(&mut self, scene: &Scene) -> Vec<Arc<RenderImage>> {
        let mut previous = std::mem::take(&mut self.images);
        let mut images = Vec::new();
        for primitive in scene.under.iter().chain(&scene.data).chain(&scene.over) {
            let Primitive::Image { raster, .. } = primitive else { continue };
            let key = Arc::as_ptr(raster) as usize;
            let entry = previous.remove(&key).unwrap_or_else(|| (raster.clone(), Arc::new(texture(raster))));
            images.push(entry.1.clone());
            self.images.insert(key, entry);
        }
        self.released.extend(previous.into_values().map(|(_, image)| image));
        images
    }

    fn report(&self, old: Viewport, cx: &mut Context<Self>) {
        let held = |view: Viewport| view.holds_x().then_some(view.x);
        if held(old) != held(self.viewport) {
            cx.emit(PlotEvent::WindowChanged(held(self.viewport)));
        }
    }

    /// Shows the home view again, without the lock that a double click's first click made.
    fn reset(&mut self, cx: &mut Context<Self>) {
        self.release(cx);
        let old = self.viewport;
        self.viewport.reset();
        self.report(old, cx);
        self.drag = None;
        cx.notify();
    }

    fn export(&self, save: bool, title: String, cx: &mut Context<Self>) {
        let Some((key, _)) = &self.prepared else { return };
        let size = key.size;
        let scale = key.scale * 2.;
        let mut viewport = self.viewport;
        let mut plot = self.plot().clone();
        let theme = self.theme.clone();
        let font = crate::fonts::install(cx).body_file;
        if !title.is_empty() {
            *plot.title_mut() = title;
        }
        let name = plot.title().replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        let name = if name.is_empty() { "Plot" } else { &name };
        let dialog = save.then(|| cx.prompt_for_new_path(std::path::Path::new("."), Some(&format!("{name}.png"))));
        cx.spawn(async move |_, cx| {
            let path = if let Some(dialog) = dialog {
                let Ok(Ok(Some(path))) = dialog.await else { return };
                Some(path)
            } else {
                None
            };
            let work = cx.background_spawn(async move {
                let scene = scene::build(scene::Frame {
                    plot: &plot,
                    viewport: &mut viewport,
                    size,
                    scale,
                    theme: &theme,
                    zoom: 1.0,
                    hover: None,
                    lag: None,
                    cache: &mut Cache::default(),
                });
                let bytes = dokime_plots::export::png(&scene, size, scale, theme.background, &[&font, crate::fonts::BODY_FILE])
                    .ok_or_else(|| std::io::Error::other("Could not render plot"))?;
                if let Some(path) = path {
                    std::fs::write(path, bytes)?;
                    Ok::<_, std::io::Error>(None)
                } else {
                    Ok(Some(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, bytes)))
                }
            });
            match work.await {
                Ok(Some(image)) => {
                    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_image(&image)));
                }
                Err(error) => eprintln!("Image export failed: {error}"),
                Ok(None) => {}
            }
        })
        .detach();
    }

    fn legend_at(&self, p: Point<Pixels>) -> Option<usize> {
        self.legend.iter().find(|(bounds, _)| bounds.contains(&p)).map(|(_, key)| *key)
    }

    fn reset_pointer(&mut self, cx: &mut Context<Self>) {
        self.drag = None;
        self.hovered = None;
        // Also for a plot that shows this one's time.
        cx.notify();
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &Window, cx: &mut Context<Self>) {
        if event.button == MouseButton::Left
            && let Some(key) = self.legend_at(event.position)
        {
            if event.click_count == 2 {
                self.viewport.hidden = Hidden::only(key);
            } else {
                self.viewport.hidden.toggle(key);
            }
            cx.emit(PlotEvent::HiddenChanged(Box::new(self.viewport.hidden)));
        } else if self.plot.navigable()
            && self.area.contains(&event.position)
            && matches!(event.button, MouseButton::Left | MouseButton::Middle)
        {
            if event.click_count == 2 && event.button == MouseButton::Left {
                self.reset(cx);
            } else {
                self.window_hovered = window.is_window_hovered();
                self.drag = Some(Drag {
                    start: event.position,
                    button: event.button,
                    pan: event.modifiers.shift || event.button == MouseButton::Middle,
                });
            }
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, inside: Option<HitboxId>, window: &Window, cx: &mut Context<Self>) {
        self.window_hovered = window.is_window_hovered();
        if let Some(drag) = self.drag {
            if event.pressed_button != Some(drag.button) {
                self.drag = None;
            } else if drag.pan {
                self.drag = Some(Drag { start: event.position, ..drag });
                let old = self.viewport;
                rect(self.area).pan(
                    position(drag.start),
                    position(event.position),
                    matches!(self.plot, Plot::TimeSeries(_)),
                    &mut self.viewport,
                );
                self.report(old, cx);
                cx.notify();
                return;
            }
        } else if inside.is_none() && self.hovered.is_none() {
            return;
        }
        self.hovered = inside;
        cx.notify();
    }

    fn mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.filter(|d| d.button == event.button) else { return };
        self.drag = None;
        let area = rect(self.area);
        if !drag.pan
            && let Some(selection) = area.selection(position(drag.start), position(event.position))
        {
            let old = self.viewport;
            area.apply_selection(selection, &mut self.viewport);
            if old.holds_x() && !self.viewport.holds_x() {
                // The samples it was locked on may be gone by now.
                self.release(cx);
            }
            self.report(old, cx);
        } else if !drag.pan && drag.button == MouseButton::Left && event.click_count == 1 {
            // A click without a drag locks the cursor where it is, or releases a locked one, in every
            // plot that shares it. A short drag that ends off the plot has no place to lock.
            if self.locked.is_some() {
                self.release(cx);
            } else if self.area.contains(&event.position) {
                let [x, y] = position(event.position);
                let fx = f64::from((x - area.x) / area.w);
                let fy = f64::from((y - area.y) / area.h);
                let x = self.viewport.x.at(fx);
                self.locked = Some((x, Some(self.viewport.y.at(1. - fy))));
                cx.emit(PlotEvent::Locked(Some(x)));
            }
        }
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollEvent, window: &Window, cx: &mut Context<Self>) {
        if !event.modifiers.secondary(cx) || !self.plot.navigable() || self.drag.is_some() || !self.area.contains(&event.position) {
            return;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        let amount = if event.modifiers.shift && delta.y == px(0.) { delta.x } else { delta.y };
        if amount == px(0.) {
            return;
        }
        let factor = (-f32::from(amount) as f64 * 0.003).clamp(-2., 2.).exp();
        let old = self.viewport;
        rect(self.area).zoom(position(event.position), factor, &mut self.viewport);
        self.report(old, cx);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for PlotView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.activation.is_none() {
            self.activation = Some(cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.reset_pointer(cx);
                }
            }));
        }
        if self.left(window) {
            self.drag = None;
        }
        let view = cx.entity();
        let painter = view.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                canvas(
                    move |bounds, window, cx| {
                        if !window.content_mask().bounds.intersects(&bounds) {
                            return None;
                        }
                        let frame = view.update(cx, |this, cx| this.prepare(bounds, window, cx))?;
                        Some((frame, window.insert_hitbox(bounds, HitboxBehavior::Normal)))
                    },
                    move |bounds, frame, window, cx| {
                        let Some(((scene, images), hitbox)) = frame else { return };
                        let started = Instant::now();
                        let released = painter.update(cx, |this, _| std::mem::take(&mut this.released));
                        for image in released {
                            // A texture already gone is fine to skip.
                            let _ = window.drop_image(image);
                        }
                        paint(&scene, &images, bounds, painter.read(cx).theme.background, window, cx);
                        let plot = painter.read(cx);
                        let cursor = window.mouse_position();
                        if let Some(drag) = plot.drag.filter(|d| !d.pan)
                            && let Some(b) = rect(plot.area).selection(position(drag.start), position(cursor))
                        {
                            let bounds = Bounds::new(point(px(b.x), px(b.y)), size(px(b.w), px(b.h)));
                            let color = plot.theme.foreground;
                            window.paint_quad(gpui_kit::quad(
                                bounds,
                                px(0.),
                                hsla(color.with_alpha(0.25)),
                                px(1.),
                                hsla(color),
                                gpui_kit::BorderStyle::Solid,
                            ));
                        }
                        let style = if plot.drag.is_some_and(|d| d.pan) {
                            CursorStyle::ClosedHand
                        } else if plot.legend_at(cursor).is_some() {
                            CursorStyle::PointingHand
                        } else if plot.area.contains(&cursor) && plot.plot.navigable() {
                            CursorStyle::Crosshair
                        } else {
                            CursorStyle::Arrow
                        };
                        window.set_cursor_style(style, &hitbox);
                        let id = hitbox.id;
                        listen(&painter, hitbox, window);
                        painter.update(cx, |this, _| {
                            this.hovered = this.hovered.map(|_| id);
                            this.stats.paint(started.elapsed());
                        });
                        // The plot under the pointer may just have left the screen, which shows once all are painted.
                        window.defer(cx, move |window, cx| {
                            painter.update(cx, |this, cx| {
                                if !this.building && this.outdated(cx.entity_id(), bounds, window, cx) {
                                    this.wait(bounds, window, cx);
                                }
                            });
                        });
                    },
                )
                .w_full()
                .flex_1()
                .min_h_0(),
            )
            .children(self.controls(window, cx))
    }
}

/// Registers the frame's pointer listeners; window-wide, so a drag continues past the plot's edge.
fn listen(view: &Entity<PlotView>, hitbox: Hitbox, window: &mut Window) {
    let id = hitbox.id;
    let bounds = hitbox.bounds;
    let target = view.clone();
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && id.is_hovered(window) {
            target.update(cx, |this, cx| this.mouse_down(event, window, cx));
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |_: &gpui_kit::MouseExitEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            target.update(cx, |this, cx| this.reset_pointer(cx));
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        let inside = id.is_hovered(window).then_some(id);
        // Capture finds the plot under the pointer before the others look at it in bubble.
        if phase == DispatchPhase::Capture {
            if inside.is_some() {
                Beats::of(window, cx).pointed = Some(target.downgrade());
            }
            target.update(cx, |this, cx| this.mouse_move(event, inside, window, cx));
        } else {
            target.update(cx, |this, cx| {
                if this.outdated(cx.entity_id(), bounds, window, cx) {
                    cx.notify();
                }
            });
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
        if phase == DispatchPhase::Capture {
            target.update(cx, |this, cx| this.mouse_up(event, cx));
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |event: &gpui_kit::PinchEvent, phase, _, cx| {
        // A touch pinch moves no pointer, so the frame's bounds, not hover, decide the target.
        if phase == DispatchPhase::Bubble && bounds.contains(&event.position) && event.delta != 0. {
            target.update(cx, |this, cx| {
                if this.plot.navigable() && this.area.contains(&event.position) {
                    let old = this.viewport;
                    rect(this.area).zoom(position(event.position), (-f64::from(event.delta)).exp(), &mut this.viewport);
                    this.report(old, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            });
        }
    });
    let target = view.clone();
    window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && hitbox.should_handle_scroll(window) {
            target.update(cx, |this, cx| this.scroll(event, window, cx));
        }
    });
}

fn paint(scene: &Scene, images: &[Arc<RenderImage>], bounds: Bounds<Pixels>, background: Color, window: &mut Window, cx: &mut App) {
    let origin = bounds.origin;
    let at = |point: [f32; 2]| origin + gpui_kit::point(px(point[0]), px(point[1]));
    let rect = |rect: &Rect| Bounds {
        origin: at([rect.x, rect.y]),
        size: size(px(rect.w), px(rect.h)),
    };
    window.paint_quad(fill(bounds, hsla(background)));
    let mut images = images.iter();
    let mut draw = |primitive: &Primitive, window: &mut Window, cx: &mut App| match primitive {
        Primitive::Line { points, color, width } => {
            // One path per line, with a subpath per unbroken run, keeps the scene's path count low.
            let mut builder = PathBuilder::stroke(px(*width));
            let mut empty = true;
            for run in points.split(|point| !(point[0].is_finite() && point[1].is_finite())).filter(|run| run.len() > 1) {
                builder.move_to(at(run[0]));
                for point in &run[1..] {
                    builder.line_to(at(*point));
                }
                empty = false;
            }
            if !empty && let Ok(path) = builder.build() {
                window.paint_path(path, hsla(*color));
            }
        }
        Primitive::Fill { points, color } => {
            let mut builder = PathBuilder::fill();
            let points: Vec<_> = points.iter().map(|point| at(*point)).collect();
            builder.add_polygon(&points, true);
            if let Ok(path) = builder.build() {
                window.paint_path(path, hsla(*color));
            }
        }
        Primitive::Rect { rect: area, color } => window.paint_quad(fill(rect(area), hsla(*color))),
        Primitive::Dot { center, radius, color } => {
            let bounds = Bounds {
                origin: at([center[0] - radius, center[1] - radius]),
                size: size(px(radius * 2.0), px(radius * 2.0)),
            };
            window.paint_quad(fill(bounds, hsla(*color)).corner_radii(px(*radius)));
        }
        Primitive::Image { rect: area, .. } => {
            if let Some(image) = images.next() {
                let _ = window.paint_image(rect(area), rect(area), Corners::default(), image.clone(), 0, false);
            }
        }
        Primitive::Text(text) => {
            let font = window.text_style().font();
            // An axis title's unit follows it in the same line, in its own fainter ink.
            let run = |len, color| TextRun {
                len,
                font: font.clone(),
                color: hsla(color),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let mut runs = vec![run(text.text.len(), text.color)];
            let mut content = text.text.clone();
            if let Some((unit, color)) = &text.unit {
                content.push(' ');
                content.push_str(unit);
                runs[0].len += 1;
                runs.push(run(unit.len(), *color));
            }
            let content = SharedString::from(content);
            let line = window.text_system().shape_line(content, px(text.size), &runs, None);
            let line_height = px(text.size * 1.3);
            let x = match text.horizontal {
                Align::Start => px(text.at[0]),
                Align::Center => px(text.at[0]) - line.width / 2.0,
                Align::End => px(text.at[0]) - line.width,
            };
            let x = x.min(bounds.size.width - line.width - px(2.)).max(px(2.));
            let y = match text.vertical {
                Align::Start => px(text.at[1]),
                Align::Center => px(text.at[1]) - line_height / 2.0,
                Align::End => px(text.at[1]) - line_height,
            };
            let _ = line.paint(origin + point(x, y), line_height, TextAlign::Left, None, window, cx);
        }
    };
    for primitive in &scene.under {
        draw(primitive, window, cx);
    }
    let area = rect(&scene.area);
    window.with_content_mask(Some(gpui_kit::ContentMask { bounds: area }), |window| {
        for primitive in &scene.data {
            draw(primitive, window, cx);
        }
    });
    for primitive in &scene.over {
        draw(primitive, window, cx);
    }
}

pub(crate) fn hsla(color: Color) -> Hsla {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    }
    .into()
}

/// A raster as a GPUI texture, which stores BGRA.
fn texture(raster: &Raster) -> RenderImage {
    let mut bgra = raster.rgba.clone();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(raster.width, raster.height, bgra).unwrap_or_else(|| image::RgbaImage::new(1, 1));
    RenderImage::new(vec![image::Frame::new(buffer)])
}

/// How long frames take to lay out and paint, and how often they arrive.
#[derive(Debug, Default)]
pub struct FrameStats {
    pub build: Samples,
    pub paint: Samples,
    /// Time between painted frames.
    pub interval: Samples,
    last_paint: Option<Instant>,
}

impl FrameStats {
    fn paint(&mut self, elapsed: Duration) {
        self.paint.push(elapsed);
        let now = Instant::now();
        if let Some(last) = self.last_paint.replace(now) {
            self.interval.push(now - last);
        }
    }
}

/// The latest durations of one kind, oldest dropped first.
#[derive(Debug, Default)]
pub struct Samples(std::collections::VecDeque<Duration>);

impl Samples {
    fn push(&mut self, sample: Duration) {
        if self.0.len() == SAMPLES {
            self.0.pop_front();
        }
        self.0.push_back(sample);
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The duration below which `fraction` of the samples fall.
    pub fn quantile(&self, fraction: f64) -> Duration {
        let mut sorted: Vec<Duration> = self.0.iter().copied().collect();
        sorted.sort();
        sorted.get(((sorted.len() as f64 - 1.0) * fraction).round().max(0.0) as usize).copied().unwrap_or_default()
    }
}

pub(crate) mod data;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{act, open};
    use dokime_plots::{Mode, TimeAxis, Trace};
    use gpui_kit::{Modifiers, PlatformInput, TestAppContext, WindowHandle, base::Root, test::TestWindowExt};

    #[gpui_kit::test]
    fn trajectory_controls_share_one_row(cx: &mut TestAppContext) {
        let (window, view) = open(cx, |_, _| {
            PlotView::new(
                Plot::Xy(dokime_plots::Xy {
                    times: vec![0., 600.].into(),
                    y: vec![Trace {
                        x: vec![1., 2.].into(),
                        y: vec![3., 4.].into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Viewport::new(Mode::Fit),
                Theme::light(),
            )
        });
        cx.simulate_window_resize(window.into(), size(px(380.), px(300.)));
        act(window, cx, |w, cx| {
            let play = w.find("play");
            for id in ["replay", "latest", "speed"] {
                assert_eq!(w.find(id).bounds().top(), play.bounds().top());
            }
            assert_eq!(play.label(), Some("Play"));
            w.click("play", cx);
        });
        act(window, cx, |w, cx| {
            assert_eq!(w.find("play").label(), Some("Pause"));
            w.click("play", cx);
        });
        act(window, cx, |w, cx| {
            assert_eq!(w.find("play").label(), Some("Play"));
            w.click("replay", cx);
        });
        act(window, cx, |w, cx| {
            assert_eq!(w.find("play").label(), Some("Pause"));
            w.click("latest", cx);
        });
        act(window, cx, |w, cx| {
            assert_eq!(w.find("play").label(), Some("Play"));
            assert!(view.read(cx).playback.held.is_none());
        });
    }

    #[gpui_kit::test]
    fn plot_gestures_in_a_narrow_window(cx: &mut TestAppContext) {
        let home = Mode::Follow { span: 10. };
        let (window, plot) = open(cx, |_, _| {
            PlotView::new(
                Plot::TimeSeries(TimeSeries {
                    y: vec![Trace {
                        x: vec![0., 5., 10.].into(),
                        y: vec![0., 1., 2.].into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Viewport::new(home),
                Theme::light(),
            )
        });
        cx.simulate_window_resize(window.into(), size(px(800.), px(1280.)));
        act(window, cx, |_, _| {});
        act(window, cx, |w, cx| {
            w.simulate_next_frame(cx);
        });
        act(window, cx, |w, cx| {
            let area = plot.read(cx).area;
            assert!(area.size.width > px(400.));
            let start = area.center();
            let end = point(area.right() + px(5.), start.y);
            w.drag(start, end, cx);
            let zoom = plot.read(cx).viewport();
            let secondary = Modifiers::secondary_key(cx);
            let wheel = |modifiers| {
                PlatformInput::Scroll(ScrollEvent {
                    position: start,
                    modifiers,
                    delta: gpui_kit::ScrollDelta::Pixels(point(px(0.), px(100.))),
                    ..Default::default()
                })
            };
            w.dispatch_event(wheel(Modifiers::default()), cx);
            assert_eq!(plot.read(cx).viewport(), zoom);
            assert_eq!(zoom.mode, Mode::HeldX);
            assert!((zoom.x.span() - 5.).abs() < 0.01);
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: start,
                    button: MouseButton::Left,
                    modifiers: Modifiers { shift: true, ..Default::default() },
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: end,
                    pressed_button: Some(MouseButton::Left),
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: end,
                    button: MouseButton::Left,
                    ..Default::default()
                }),
                cx,
            );
            assert!(plot.read(cx).viewport().x.min < zoom.x.min);
            assert!(plot.read(cx).drag.is_none());
            let panned = plot.read(cx).viewport();
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: start,
                    button: MouseButton::Middle,
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position: point(start.x - px(100.), start.y),
                    pressed_button: Some(MouseButton::Middle),
                    ..Default::default()
                }),
                cx,
            );
            w.dispatch_event(
                PlatformInput::MouseUp(MouseUpEvent {
                    position: point(start.x - px(100.), start.y),
                    button: MouseButton::Middle,
                    ..Default::default()
                }),
                cx,
            );
            assert!(plot.read(cx).viewport().x.min > panned.x.min, "a middle-button drag pans");
            assert!(plot.read(cx).drag.is_none());
            w.dispatch_event(wheel(secondary), cx);
            assert!(plot.read(cx).viewport().x.span() < zoom.x.span());
            w.dispatch_event(
                PlatformInput::MouseDown(MouseDownEvent {
                    position: start,
                    button: MouseButton::Left,
                    click_count: 2,
                    ..Default::default()
                }),
                cx,
            );
            assert_eq!(plot.read(cx).viewport().mode, home);
        });
        for _ in 0..4 {
            act(window, cx, |w, cx| {
                w.simulate_next_frame(cx);
            });
        }
        act(window, cx, |w, cx| {
            // A press too close to the edge to select a range locks nothing once released outside,
            // but still lets go of a locked cursor.
            let area = plot.read(cx).area;
            let edge = point(area.right() - px(1.), area.center().y);
            let outside = edge + point(px(6.), px(0.));
            for (released, locks) in [(outside, false), (edge, true), (outside, false)] {
                w.drag(edge, released, cx);
                assert_eq!(plot.read(cx).locked.is_some(), locks);
            }
        });
    }

    /// Ten seconds of a signal, up to `end`.
    fn page(end: i32) -> Plot {
        let x: Vec<f64> = (0..=100).map(|n| f64::from(end) - 10. + f64::from(n) / 10.).collect();
        Plot::TimeSeries(TimeSeries {
            y: vec![Trace {
                y: x.clone().into(),
                x: x.into(),
                ..Default::default()
            }],
            ..Default::default()
        })
    }

    fn point_at(position: Point<Pixels>, window: WindowHandle<Root>, cx: &mut TestAppContext) {
        let event = MouseMoveEvent { position, ..Default::default() };
        act(window, cx, |w, cx| {
            w.dispatch_event(PlatformInput::MouseMove(event), cx);
        });
    }

    #[gpui_kit::test]
    fn plots_read_the_time_under_a_resting_pointer_together(cx: &mut TestAppContext) {
        struct Stack(Vec<Entity<PlotView>>);
        impl Render for Stack {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full().flex().flex_col().children(self.0.iter().map(|plot| div().w_full().h(px(220.)).child(plot.clone())))
            }
        }
        // The pointer comes to rest on the second. The third is zoomed, so it stands still, and the
        // last is on another clock.
        let mut zoomed = Viewport::new(Mode::Fit);
        (zoomed.mode, zoomed.x) = (Mode::HeldX, Range { min: 2., max: 14. });
        let views = [Viewport::new(Mode::Fit), Viewport::new(Mode::Fit), zoomed, Viewport::new(Mode::Fit)];
        let (window, stack) = open(cx, |_, cx| Stack(views.map(|view| cx.new(|_| PlotView::new(page(10), view, Theme::light()))).into()));
        let plots = stack.read_with(cx, |stack, _| stack.0.clone());
        let frames = |cx: &mut TestAppContext, count: usize| {
            for _ in 0..count {
                cx.executor().advance_clock(Duration::from_millis(16));
                act(window, cx, |w, cx| {
                    w.simulate_next_frame(cx);
                });
            }
        };
        // The time at each cursor as drawn.
        let times = |cx: &mut TestAppContext| -> Vec<Option<f64>> {
            let time = |plot: &PlotView| {
                let (key, scene) = plot.prepared.as_ref()?;
                key.hover.map(|[x, _]| key.viewport.x.at(((x - scene.area.x) / scene.area.w).into()))
            };
            plots.iter().map(|plot| plot.read_with(cx, |plot, _| time(plot))).collect()
        };
        let same = |a: Option<f64>, b: Option<f64>| a.zip(b).is_some_and(|(a, b)| (a - b).abs() < 1e-3);
        let feed = |cx: &mut TestAppContext, end: i32| {
            for (index, plot) in plots.iter().enumerate() {
                let mut page = page(end);
                if let (3, Plot::TimeSeries(page)) = (index, &mut page) {
                    page.axes.time_origin = Some(TimeAxis { zero: 0., epoch_offset: 1e9 });
                }
                plot.update(cx, |plot, cx| {
                    plot.set_window(Some(10.), cx);
                    plot.set_plot(page, cx);
                });
            }
        };
        let rest = |cx: &mut TestAppContext| {
            frames(cx, 150);
            let builds = |cx: &mut TestAppContext| -> Vec<usize> {
                plots.iter().map(|plot| plot.read_with(cx, |plot, _| plot.stats().build.len())).collect()
            };
            plots.iter().for_each(|plot| plot.update(cx, |plot, _| plot.clear_stats()));
            // Not even where something else redraws the window.
            stack.update(cx, |_, cx| cx.notify());
            for _ in 0..10 {
                act(window, cx, |w, cx| assert_eq!(w.simulate_next_frame(cx), 0));
            }
            assert_eq!(builds(cx), [0; 4]);
        };
        feed(cx, 10);
        frames(cx, 20);
        let center = plots[1].read_with(cx, |plot, _| plot.area.center());
        point_at(center, window, cx);
        feed(cx, 11);
        frames(cx, 10);

        plots.iter().for_each(|plot| plot.update(cx, |plot, _| plot.clear_stats()));
        let mut moves = Vec::new();
        let first = times(cx);
        // Until it comes to rest, and beyond.
        for _ in 0..150 {
            frames(cx, 1);
            let times = times(cx);
            assert!(same(times[0], times[1]) && same(times[2], times[1]) && times[3].is_none(), "{times:?}");
            moves.push(plots[1].read_with(cx, |plot, _| plot.viewport().x.max));
        }
        assert!(times(cx)[1] > first[1]);
        moves.dedup();
        for plot in &plots {
            let builds = plot.read_with(cx, |plot, _| plot.stats().build.len());
            assert!(moves.len() > 8 && builds <= moves.len(), "{builds} builds for {} moves", moves.len());
        }
        // Once the plot under the pointer rests, no other keeps asking for frames.
        rest(cx);

        // A locked cursor keeps its own time.
        let before = times(cx);
        plots[0].update(cx, |plot, _| plot.locked = Some((5., Some(5.))));
        feed(cx, 12);
        frames(cx, 40);
        let later = times(cx);
        assert!(same(later[2], later[1]) && same(later[0], Some(5.)) && later[1] > before[1], "{later:?}");
        plots[0].update(cx, |plot, cx| plot.unlock(cx));
        // Nor does one under the pointer keep the others busy.
        plots[1].update(cx, |plot, _| plot.locked = Some((5., Some(5.))));
        feed(cx, 13);
        rest(cx);
        plots[1].update(cx, |plot, cx| plot.unlock(cx));

        // Where the pointer leaves the plot, or the plot the window, nothing is left to read.
        let hidden = [None, None, None, None];
        point_at(point(px(5.), px(895.)), window, cx);
        frames(cx, 4);
        assert_eq!(times(cx), hidden);
        point_at(center, window, cx);
        rest(cx);
        assert!(times(cx)[0].is_some() && times(cx)[2].is_some());
        // The test window never counts as hovered, so this is one that the pointer has left as
        // Windows reports it, with a redraw and no exit event.
        for plot in &plots {
            plot.update(cx, |plot, _| plot.window_hovered = true);
        }
        act(window, cx, |w, _| w.refresh());
        frames(cx, 2);
        assert_eq!(times(cx), hidden);
        rest(cx);
        // The next move shows it again.
        point_at(center, window, cx);
        rest(cx);
        assert!(times(cx)[0].is_some() && times(cx)[2].is_some());
        stack.update(cx, |stack, cx| {
            stack.0[1] = cx.new(|_| PlotView::new(page(10), Viewport::new(Mode::Fit), Theme::light()));
            cx.notify();
        });
        frames(cx, 6);
        let left = times(cx);
        assert_eq!([left[0], left[2], left[3]], [None; 3]);
    }

    #[gpui_kit::test]
    fn a_whole_live_run_glides_from_its_first_sample_until_it_ends(cx: &mut TestAppContext) {
        const WHOLE: Option<f64> = Some(f64::INFINITY);
        // A run of `end` seconds, whose value and one marker are its time.
        let page = |end: f64| {
            let x: Vec<f64> = (0..=(end * 2.) as u32).map(|n| f64::from(n) / 2.).collect();
            let mut plot = TimeSeries {
                y: vec![Trace {
                    y: x.clone().into(),
                    x: x.into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            plot.axes.markers = vec![dokime_plots::Marker {
                x: end,
                label: "Newest".into(),
                color: Theme::light().trace(0),
            }];
            Plot::TimeSeries(plot)
        };
        let (window, plot) = open(cx, |_, _| PlotView::new(page(0.), Viewport::new(Mode::Fit), Theme::light()));
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        // Long after the start of the clock that the plots move on.
        cx.executor().advance_clock(Duration::from_secs(36_000));
        let frames = |cx: &mut TestAppContext, millis: u64| -> Vec<Viewport> {
            (0..millis / 16)
                .map(|_| {
                    cx.executor().advance_clock(Duration::from_millis(16));
                    act(window, cx, |w, cx| {
                        w.simulate_next_frame(cx);
                    });
                    plot.read_with(cx, |plot, _| plot.viewport())
                })
                .collect()
        };
        let moves = |frames: &[Viewport]| frames.windows(2).filter(|pair| pair[0].x != pair[1].x).count();
        let send = |cx: &mut TestAppContext, end: f64| plot.update(cx, |plot, cx| plot.set_plot(page(end), cx));

        // Its first sample shows as it does in a run that has ended.
        let fitted = frames(cx, 200).pop().unwrap();
        plot.update(cx, |plot, cx| plot.set_window(WHOLE, cx));
        assert_eq!((frames(cx, 200).pop().unwrap().x, fitted.x.contains(0.)), (fitted.x, true));

        let mut shown = Vec::new();
        for end in 1..=12 {
            send(cx, end.into());
            shown.extend(frames(cx, 992));
        }
        assert!(shown[8..].iter().all(|view| view.x.min == 0.) && shown[8..].is_sorted_by(|a, b| a.x.max <= b.x.max));
        let steps: Vec<f64> = shown[shown.len() / 2..].windows(2).map(|pair| pair[1].x.max - pair[0].x.max).collect();
        assert!(steps.iter().all(|step| *step < 0.1), "{steps:?}");
        assert!(steps.iter().filter(|step| **step > 0.).count() > 100, "{steps:?}");
        // y already fits the samples about to slide in.
        let early = shown[shown.len() - 50];
        assert!(early.x.max < 11.5 && early.y.max > 12., "{early:?}");
        assert_eq!(frames(cx, 2000).pop().unwrap().x, Range { min: 0., max: 12. });

        // A locked cursor keeps its time, which never leaves a whole run, so the view moves on.
        plot.update(cx, |plot, _| plot.locked = Some((5., Some(5.))));
        send(cx, 13.);
        assert!(moves(&frames(cx, 2000)) > 20);
        plot.update(cx, |plot, cx| {
            assert!(plot.locked == Some((5., Some(5.))) && plot.newest.is_none() && plot.viewport().x.max == 13.);
            plot.unlock(cx);
        });

        // A zoomed view stays where it is, and a reset shows the whole run again.
        plot.update(cx, |plot, _| plot.viewport.zoom(0.5, 0.5, 0.5, 1.));
        let zoomed = frames(cx, 64).pop().unwrap().x;
        send(cx, 14.);
        assert_eq!((frames(cx, 2000).pop().unwrap().x, zoomed.span()), (zoomed, 6.5));
        plot.update(cx, |plot, cx| plot.reset(cx));
        assert_eq!(frames(cx, 200).pop().unwrap().x, Range { min: 0., max: 14. });

        // Off screen it stops, and is up to date when it is back.
        cx.simulate_window_resize(window.into(), size(px(800.), px(0.)));
        for end in 15..=20 {
            send(cx, end.into());
            assert_eq!(moves(&frames(cx, 992)), 0);
        }
        plot.read_with(cx, |plot, _| assert!(!plot.waiting && !plot.building));
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        assert_eq!(frames(cx, 2000).pop().unwrap().x.max, 20.);

        // The longer the run, the less often a second is a pixel.
        send(cx, 1800.);
        frames(cx, 2000);
        let mut shown = Vec::new();
        for half in 1..=16 {
            send(cx, 1800. + f64::from(half) / 2.);
            shown.extend(frames(cx, 496));
        }
        assert!((2..=9).contains(&moves(&shown)), "{}", moves(&shown));

        // Another time window starts on its own page, and the end of the run shows all of it at once.
        send(cx, 1809.);
        plot.update(cx, |plot, cx| plot.set_window(Some(10.), cx));
        assert_eq!(frames(cx, 64).pop().unwrap().x, Range { min: 1799., max: 1809. });
        plot.update(cx, |plot, cx| plot.set_window(WHOLE, cx));
        send(cx, 1900.);
        let shown = frames(cx, 64).pop().unwrap().x;
        assert!(shown.min == 0. && shown.max < 1900., "{shown:?}");

        // Also one picked while the plot is off screen, however little of the run has come since.
        send(cx, 36_000.);
        plot.update(cx, |plot, cx| plot.set_window(Some(10.), cx));
        frames(cx, 2000);
        cx.simulate_window_resize(window.into(), size(px(800.), px(0.)));
        frames(cx, 64);
        plot.update(cx, |plot, cx| plot.set_window(WHOLE, cx));
        send(cx, 36_000.5);
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        assert_eq!(frames(cx, 96).pop().unwrap().x.min, 0.);
        send(cx, 36_100.);
        frames(cx, 64);
        plot.update(cx, |plot, cx| {
            plot.locked = Some((5., Some(5.)));
            plot.set_window(None, cx);
        });
        assert_eq!(frames(cx, 64).pop().unwrap().x, Range { min: 0., max: 36_100. });
    }

    #[gpui_kit::test]
    fn a_live_plot_glides_between_pages_until_it_rests_or_leaves_the_screen(cx: &mut TestAppContext) {
        let (window, plot) = open(cx, |_, _| PlotView::new(page(10), Viewport::new(Mode::Fit), Theme::light()));
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        // Each frame's right edge over a stretch of time.
        let frames = |cx: &mut TestAppContext, millis: u64| -> Vec<f64> {
            (0..millis / 16)
                .map(|_| {
                    cx.executor().advance_clock(Duration::from_millis(16));
                    act(window, cx, |w, cx| {
                        w.simulate_next_frame(cx);
                    });
                    plot.read_with(cx, |plot, _| plot.viewport().x.max)
                })
                .collect()
        };
        plot.update(cx, |plot, cx| plot.set_window(Some(10.), cx));
        frames(cx, 1000);
        plot.update(cx, |plot, cx| plot.set_plot(page(11), cx));
        let mut edges = frames(cx, 480);
        // The window stays full on the way.
        plot.read_with(cx, |plot, _| assert!((plot.viewport().x.span() - 10.).abs() < 1e-6, "{:?}", plot.viewport().x));
        edges.extend(frames(cx, 1520));
        assert!(edges.is_sorted() && edges.iter().filter(|edge| (10.1..10.9).contains(*edge)).count() > 20, "{edges:?}");
        plot.read_with(cx, |plot, _| {
            assert_eq!(plot.viewport().x, Range { min: 1., max: 11. });
            assert!(!plot.waiting && !plot.building);
        });

        // A cursor that moves in every frame, which lays the plot out each time, does not hold it up.
        plot.update(cx, |plot, cx| {
            plot.set_plot(page(11), cx);
            plot.set_plot(page(12), cx);
        });
        let mut edges = Vec::new();
        for frame in 0..100 {
            point_at(point(px(300. + frame as f32), px(300.)), window, cx);
            edges.extend(frames(cx, 16));
        }
        // Nor do other plots that take the beat while this one is laid out.
        act(window, cx, |w, cx| {
            plot.update(cx, |plot, cx| {
                let building = std::mem::replace(&mut plot.building, true);
                plot.glide(plot.area, None, w, cx);
                plot.build(plot.area, w, cx);
                assert!(plot.waiting);
                plot.building = building;
                plot.set_plot(page(13), cx);
            })
        });
        assert!(frames(cx, 480).last() > Some(&12.));
        edges.dedup();
        assert!(edges.is_sorted() && edges.len() > 8, "{edges:?}");

        // Off screen it stops, even in the middle of a move, and keeps no more than it would show.
        plot.update(cx, |plot, cx| plot.set_plot(page(14), cx));
        frames(cx, 200);
        cx.simulate_window_resize(window.into(), size(px(800.), px(0.)));
        frames(cx, 200);
        for end in 15..40 {
            plot.update(cx, |plot, cx| plot.set_plot(page(end), cx));
            frames(cx, 1000);
        }
        plot.read_with(cx, |plot, _| {
            let Plot::TimeSeries(data) = &plot.plot else { unreachable!() };
            assert!(plot.viewport().x.max < 15. && data.y[0].x.len() < 125, "{:?}", plot.viewport().x);
            assert!(!plot.waiting && !plot.building);
        });
        cx.simulate_window_resize(window.into(), size(px(800.), px(600.)));
        assert_eq!(frames(cx, 2000).last(), Some(&39.));

        // A locked view stands still, also once the run has ended and its last page is in.
        let y = plot.read_with(cx, |plot, _| plot.viewport().y);
        plot.update(cx, |plot, cx| {
            plot.locked = Some((35., Some(35.)));
            plot.set_plot(page(90), cx);
        });
        frames(cx, 200);
        plot.read_with(cx, |plot, _| assert_eq!((plot.viewport().x.max, plot.viewport().y), (39., y)));
        // Hiding a trace fits y once to what is visible, up to the sample after it at 80.
        plot.update(cx, |plot, cx| plot.toggle_trace(7, cx));
        frames(cx, 200);
        plot.read_with(cx, |plot, _| {
            assert!(plot.locked.is_some() && (80.0..85.).contains(&plot.viewport().y.max), "{:?}", plot.viewport().y);
        });
        plot.update(cx, |plot, cx| plot.toggle_trace(7, cx));
        // A reset lets go of the lock.
        plot.update(cx, |plot, cx| plot.reset(cx));
        assert_eq!(frames(cx, 200).last(), Some(&90.));
        plot.update(cx, |plot, cx| {
            plot.restart();
            plot.set_plot(page(39), cx);
        });
        frames(cx, 200);
        plot.update(cx, |plot, _| plot.locked = Some((35., Some(35.))));
        plot.update(cx, |plot, cx| {
            plot.set_plot(page(40), cx);
            plot.set_window(None, cx);
            plot.set_plot(page(41), cx);
        });
        assert_eq!(frames(cx, 200).last(), Some(&39.));
        plot.update(cx, |plot, cx| {
            // It has kept its first samples, which the last page no longer holds.
            let Plot::TimeSeries(data) = &plot.plot else { unreachable!() };
            assert!(data.y[0].x[0] <= 29.);
            plot.unlock(cx);
            let Plot::TimeSeries(data) = &plot.plot else { unreachable!() };
            assert!(plot.glide.is_none() && data.y[0].x[0] == 31.);
            plot.set_window(Some(10.), cx);
            plot.set_plot(page(41), cx);
        });
        frames(cx, 200);

        // Unlocked after its samples have moved on, it shows no line across those it let go.
        plot.update(cx, |plot, cx| {
            let from = |mut page: Plot, zero| {
                let Plot::TimeSeries(data) = &mut page else { unreachable!() };
                data.axes.time_origin = Some(dokime_plots::model::TimeAxis { zero, epoch_offset: 0. });
                page
            };
            plot.set_plot(from(page(41), 31.), cx);
            plot.locked = Some((35., Some(35.)));
            plot.set_plot(from(page(60), 50.), cx);
            plot.unlock(cx);
            let Plot::TimeSeries(data) = &plot.plot else { unreachable!() };
            assert_eq!(data.axes.time_origin.map(|origin| origin.zero), Some(31.));
            // Zoomed in, it does not glide, but its axis still counts on.
            let fit = std::mem::replace(&mut plot.viewport.mode, Mode::Held);
            plot.set_plot(from(page(60), 50.), cx);
            plot.viewport.mode = fit;
            let Plot::TimeSeries(data) = &plot.plot else { unreachable!() };
            assert_eq!(data.axes.time_origin.map(|origin| origin.zero), Some(31.));
            cx.notify();
        });
        frames(cx, 64);
        plot.update(cx, |plot, cx| {
            assert_eq!(plot.viewport().x, Range { min: 50., max: 60. });
            plot.set_plot(page(41), cx);
        });
        frames(cx, 200);

        // The end of the run shows everything at once.
        plot.update(cx, |plot, cx| {
            plot.set_plot(page(42), cx);
            plot.set_window(None, cx);
        });
        assert_eq!(frames(cx, 64).last(), Some(&42.));

        // So does asking for the whole run in the middle of one.
        plot.update(cx, |plot, cx| {
            plot.set_window(Some(10.), cx);
            plot.set_plot(page(43), cx);
        });
        frames(cx, 200);
        plot.update(cx, |plot, cx| {
            let x: Vec<f64> = (0..=43).map(f64::from).collect();
            plot.set_plot(
                Plot::TimeSeries(TimeSeries {
                    y: vec![Trace {
                        y: x.clone().into(),
                        x: x.into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                cx,
            );
            plot.set_window(None, cx);
        });
        frames(cx, 64);
        plot.read_with(cx, |plot, _| assert_eq!(plot.viewport().x, Range { min: 0., max: 43. }));
    }
}
