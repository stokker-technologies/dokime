// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Paint renderer-neutral scenes at the browser's current pixel density.

use dokime_plots::{
    Color, Plot, Theme, Viewport,
    scene::{self, Align, Cache, Frame, Primitive, Readout, Rect},
};
use dokime_presentation::{plots::window_mode, report};
use leptos::{html, prelude::*};
use send_wrapper::SendWrapper;
use wasm_bindgen::{Clamped, JsCast, prelude::Closure};
use web_sys::{CanvasRenderingContext2d as Context, HtmlCanvasElement, ImageData, PointerEvent, ResizeObserver};

pub fn theme() -> Theme {
    let css = window().get_computed_style(&document().document_element().unwrap()).unwrap().unwrap();
    let sample: HtmlCanvasElement = document().create_element("canvas").unwrap().unchecked_into();
    let keys = [
        "--background",
        "--foreground",
        "--muted-foreground",
        "--border",
        "--ring",
        "--warning",
        "--chart-1",
        "--chart-2",
        "--chart-3",
        "--chart-4",
        "--chart-5",
        "--chart-6",
        "--chart-7",
        "--chart-8",
    ];
    let ctx = context(&sample);
    for (i, key) in keys.iter().enumerate() {
        ctx.set_fill_style_str(&css.get_property_value(key).unwrap());
        ctx.fill_rect(i as f64, 0., 1., 1.);
    }
    let pixels = ctx.get_image_data(0., 0., keys.len() as f64, 1.).unwrap().data();
    let colors: Vec<_> = pixels.as_chunks::<4>().0.iter().copied().map(Color::from_rgba8).collect();
    Theme {
        background: colors[0],
        foreground: colors[1],
        muted: colors[2],
        grid: colors[3],
        crosshair: colors[4],
        warning: colors[5],
        palette: colors[6..].to_vec(),
    }
}

fn color(c: Color) -> String {
    let [r, g, b, a] = c.to_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

fn context(canvas: &HtmlCanvasElement) -> Context {
    canvas.get_context("2d").unwrap().unwrap().unchecked_into()
}

fn paint(ctx: &Context, list: &[Primitive]) {
    let font = window().get_computed_style(&ctx.canvas().unwrap()).unwrap().unwrap().get_property_value("font-family").unwrap();
    for item in list {
        match item {
            Primitive::Line { points, .. } | Primitive::Fill { points, .. } => {
                ctx.begin_path();
                let mut start = true;
                for &[x, y] in points {
                    if !x.is_finite() || !y.is_finite() {
                        start = true;
                        continue;
                    }
                    if start {
                        ctx.move_to(x.into(), y.into());
                        start = false
                    } else {
                        ctx.line_to(x.into(), y.into())
                    }
                }
                if let Primitive::Line { width, color: c, .. } = item {
                    ctx.set_stroke_style_str(&color(*c));
                    ctx.set_line_width((*width).into());
                    ctx.stroke();
                } else if let Primitive::Fill { color: c, .. } = item {
                    ctx.set_fill_style_str(&color(*c));
                    ctx.fill();
                }
            }
            Primitive::Rect { rect: r, color: c } => {
                ctx.set_fill_style_str(&color(*c));
                ctx.fill_rect(r.x.into(), r.y.into(), r.w.into(), r.h.into());
            }
            Primitive::Dot { center, radius, color: c } => {
                ctx.begin_path();
                let _ = ctx.arc(center[0].into(), center[1].into(), (*radius).into(), 0., std::f64::consts::TAU);
                ctx.set_fill_style_str(&color(*c));
                ctx.fill();
            }
            Primitive::Image { rect: r, raster } => {
                let buffer: HtmlCanvasElement = document().create_element("canvas").unwrap().unchecked_into();
                buffer.set_width(raster.width);
                buffer.set_height(raster.height);
                if let Ok(image) = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&raster.rgba), raster.width, raster.height) {
                    let _ = context(&buffer).put_image_data(&image, 0., 0.);
                    let _ = ctx.draw_image_with_html_canvas_element_and_dw_and_dh(&buffer, r.x.into(), r.y.into(), r.w.into(), r.h.into());
                }
            }
            Primitive::Text(t) => {
                ctx.set_font(&format!("{}px {font}", t.size));
                ctx.set_text_align(match t.horizontal {
                    Align::Start => "left",
                    Align::Center => "center",
                    Align::End => "right",
                });
                ctx.set_text_baseline(match t.vertical {
                    Align::Start => "top",
                    Align::Center => "middle",
                    Align::End => "bottom",
                });
                ctx.set_fill_style_str(&color(t.color));
                match &t.unit {
                    // An axis title's unit follows it, a space apart, in its own fainter ink.
                    Some((unit, ink)) => {
                        let width = |s: &str| ctx.measure_text(s).map_or(0., |m| m.width());
                        let (head, tail) = (format!("{} ", t.text), unit.as_str());
                        let total = width(&head) + width(tail);
                        let start = f64::from(t.at[0])
                            - match t.horizontal {
                                Align::Start => 0.,
                                Align::Center => total / 2.,
                                Align::End => total,
                            };
                        ctx.set_text_align("left");
                        let _ = ctx.fill_text(&head, start, t.at[1].into());
                        ctx.set_fill_style_str(&color(*ink));
                        let _ = ctx.fill_text(tail, start + width(&head), t.at[1].into());
                    }
                    None => {
                        let _ = ctx.fill_text(&t.text, t.at[0].into(), t.at[1].into());
                    }
                }
            }
        }
    }
}

type Point = [f32; 2];
/// What the charts of a group share, by the clock they are on.
#[derive(Clone, Copy, Default)]
pub struct Cursor {
    /// The time under the pointer.
    at: RwSignal<Option<(Option<f64>, f64)>>,
    /// The time a click last locked them at, or `None` for its release.
    lock: RwSignal<Option<(Option<f64>, Option<f64>)>>,
}

struct Drag {
    id: i32,
    start: Point,
    pan: bool,
}

fn point(e: &PointerEvent) -> Point {
    [e.offset_x() as f32, e.offset_y() as f32]
}

struct Chart {
    model: Plot,
    detail: Option<crate::detail::Detail>,
    last: usize,
    view: Viewport,
    theme: Theme,
    area: Rect,
    legend: Vec<(Rect, usize)>,
    hover: Option<[f32; 2]>,
    cache: Cache,
    drag: Option<Drag>,
    touches: Vec<(i32, Point)>,
    tap: Option<Point>,
    last_tap: Option<(f64, Point)>,
    cursor: Cursor,
    /// A cursor a click or tap locked in place, in data coordinates; another click releases it. One
    /// locked in another chart has only a time.
    locked: Option<(f64, Option<f64>)>,
    /// What the last frame's cursor read, for the statistics table under the plot.
    readout: RwSignal<Readout>,
}

impl Chart {
    fn hover(&mut self, p: Option<Point>) {
        self.hover = p;
        if let Some(clock) = self.model.clock() {
            let x = match self.locked {
                Some((x, _)) => Some(x),
                None => p.and_then(|p| self.area.cursor_x(self.view.x, p)),
            };
            self.cursor.at.set(x.map(|x| (clock, x)));
        }
    }

    /// Locks the cursor of every chart on this one's clock, or releases them.
    fn lock(&mut self, locked: Option<(f64, Option<f64>)>) {
        self.locked = locked;
        if let Some(clock) = self.model.clock() {
            self.cursor.lock.set(Some((clock, locked.map(|(x, _)| x))));
        }
    }

    /// Locks the cursor at `p`, or releases a locked one.
    fn toggle_lock(&mut self, p: Point) {
        let locked = match self.locked {
            Some(_) => None,
            None if self.area.contains(p) => {
                let fx = f64::from((p[0] - self.area.x) / self.area.w);
                let fy = f64::from((p[1] - self.area.y) / self.area.h);
                Some((self.view.x.at(fx), Some(self.view.y.at(1. - fy))))
            }
            None => None,
        };
        self.lock(locked);
        self.hover(Some(p));
    }

    /// Where the cursor is drawn: the locked point, or the pointer.
    fn cursor_point(&self) -> Option<Point> {
        let (x, y) = self.locked?;
        let down = |y| self.area.y + (1. - self.view.y.fraction(y) as f32) * self.area.h;
        Some([self.area.x + self.view.x.fraction(x) as f32 * self.area.w, y.map_or(0., down)])
    }

    fn cancel(&mut self) {
        self.drag = None;
        self.touches.clear();
        self.tap = None;
        self.last_tap = None;
        self.hover(None);
    }

    fn down(&mut self, e: &PointerEvent) {
        let p = point(e);
        let id = e.pointer_id();
        if e.pointer_type() == "touch" {
            self.touches.push((id, [e.client_x() as f32, e.client_y() as f32]));
            self.tap = (self.touches.len() == 1).then_some(p);
            self.hover(None);
        } else if self.area.contains(p) && self.model.navigable() && matches!(e.button(), 0 | 1) {
            e.prevent_default();
            self.drag = Some(Drag {
                id,
                start: p,
                pan: e.shift_key() || e.button() == 1,
            });
        } else {
            return;
        }
        let _ = e.target().unwrap().unchecked_into::<HtmlCanvasElement>().set_pointer_capture(id);
    }

    fn moved(&mut self, e: &PointerEvent) {
        let p = point(e);
        let time = matches!(self.model, Plot::TimeSeries(_));
        if e.pointer_type() == "touch" {
            let Some(i) = self.touches.iter().position(|t| t.0 == e.pointer_id()) else { return };
            let next = [e.client_x() as f32, e.client_y() as f32];
            let old = std::mem::replace(&mut self.touches[i].1, next);
            if self.touches.len() == 1 {
                if self.tap.is_some_and(|a| (a[0] - p[0]).hypot(a[1] - p[1]) < 4.) {
                    return;
                }
                self.tap = None;
                window().scroll_by_with_x_and_y(0., (old[1] - next[1]).into());
            } else if self.touches.len() == 2 && self.model.navigable() {
                let other = self.touches[1 - i].1;
                let distance = |q: Point| (q[0] - other[0]).hypot(q[1] - other[1]).max(1.);
                let center = |q: Point| [p[0] - next[0] + (q[0] + other[0]) / 2., p[1] - next[1] + (q[1] + other[1]) / 2.];
                self.area.pan(center(old), center(next), time, &mut self.view);
                self.area.zoom(center(next), (distance(old) / distance(next)).into(), &mut self.view);
            }
            return;
        }
        if self.drag.is_some()
            && (e.client_x() < 0
                || e.client_y() < 0
                || e.client_x() >= document().document_element().unwrap().client_width()
                || e.client_y() >= document().document_element().unwrap().client_height())
        {
            self.cancel();
            return;
        }
        if let Some(d) = &mut self.drag {
            if d.id != e.pointer_id() {
                return;
            }
            if e.buttons() & 5 == 0 {
                self.drag = None;
            } else if d.pan {
                self.area.pan(d.start, p, time, &mut self.view);
                d.start = p;
            }
        }
        self.hover(Some(p));
    }

    fn up(&mut self, e: &PointerEvent) {
        let p = point(e);
        if e.pointer_type() == "touch" {
            self.touches.retain(|t| t.0 != e.pointer_id());
            if self.tap.take().is_some() {
                let now = e.time_stamp();
                if self.last_tap.take().is_some_and(|(t, a)| now - t < 350. && (a[0] - p[0]).hypot(a[1] - p[1]) < 24.) {
                    self.view.reset();
                    self.lock(None);
                    self.hover(None);
                } else {
                    self.last_tap = Some((now, p));
                    self.toggle_lock(p);
                }
            }
        } else if let Some(d) = self.drag.take()
            && !d.pan
        {
            match self.area.selection(d.start, p) {
                Some(b) => self.area.apply_selection(b, &mut self.view),
                // A click without a drag locks or releases the cursor; a double click resets instead.
                None if e.button() == 0 && e.detail() < 2 => self.toggle_lock(p),
                None => {}
            }
        }
    }

    fn draw(&mut self, canvas: &HtmlCanvasElement, index: usize) {
        let scale = window().device_pixel_ratio();
        let w = canvas.client_width() as f32;
        let h = canvas.client_height() as f32;
        if w < 1. || h < 1. {
            return;
        }
        if let Some(detail) = &mut self.detail {
            detail.update(&mut self.model, &self.view, f64::from(w) * scale, index < self.last);
        }
        match &mut self.model {
            Plot::Xy(x) => x.shown_until = Some(index + 1),
            Plot::GridChart(g) => g.selected = index,
            _ => (),
        }
        self.cache.local_time = Some(|ms, date| {
            let t = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64));
            let mut label =
                if date { format!("{:04}-{:02}-{:02} ", t.get_full_year(), t.get_month() + 1, t.get_date()) } else { String::new() };
            label.push_str(&format!("{:02}:{:02}:{:02}.{:03}", t.get_hours(), t.get_minutes(), t.get_seconds(), t.get_milliseconds()));
            label
        });
        let hover = self.cursor_point().or(self.hover).or_else(|| {
            let clock = self.model.clock()?;
            let (other, x) = self.cursor.at.get()?;
            (clock == other).then(|| [self.area.x + self.view.x.fraction(x) as f32 * self.area.w, 0.])
        });
        let selection = self.drag.as_ref().filter(|d| !d.pan).and_then(|d| self.area.selection(d.start, self.hover?));
        let scene = scene::build(Frame {
            plot: &self.model,
            viewport: &mut self.view,
            size: [w - 14., h],
            scale: scale as f32,
            theme: &self.theme,
            zoom: 1.0,
            hover: if selection.is_some() { None } else { hover },
            lag: None,
            cache: &mut self.cache,
        });
        self.area = scene.area;
        self.legend = scene.legend;
        if self.readout.with_untracked(|r| r != &scene.readout) {
            self.readout.set(scene.readout.clone());
        }
        canvas.set_width((f64::from(w) * scale).round() as u32);
        canvas.set_height((f64::from(h) * scale).round() as u32);
        let ctx = context(canvas);
        let _ = ctx.scale(scale, scale);
        paint(&ctx, &scene.under);
        ctx.save();
        ctx.begin_path();
        let r = self.area;
        ctx.rect(r.x.into(), r.y.into(), r.w.into(), r.h.into());
        ctx.clip();
        paint(&ctx, &scene.data);
        ctx.restore();
        paint(&ctx, &scene.over);
        if let Some(b) = selection {
            ctx.set_fill_style_str(&color(self.theme.foreground.with_alpha(0.2)));
            ctx.set_stroke_style_str(&color(self.theme.foreground));
            ctx.set_line_width(1.);
            ctx.fill_rect(b.x.into(), b.y.into(), b.w.into(), b.h.into());
            ctx.stroke_rect(b.x.into(), b.y.into(), b.w.into(), b.h.into());
        }
    }
}

/// A plot as one card's body: the chart, its playback controls, the description, then the
/// statistics table that doubles as the legend (swatch, cursor values, whole-run statistics).
pub fn plot(
    chart: report::Chart<'static>, theme: Theme, cursor: Cursor, window: RwSignal<Option<f64>>, description: Option<String>,
) -> AnyView {
    let report::Chart {
        plot: mut model,
        statistics,
        context,
        x_key,
    } = chart;
    let detail = dokime_protocol::zoom::Pyramid::read(context).and_then(|p| crate::detail::Detail::new(&mut model, p));
    let readout = RwSignal::new(Readout::default());
    let last = report::samples(&model).saturating_sub(1);
    let index = RwSignal::new(last);
    let clock = RwSignal::new(None::<(usize, f64)>);
    let speed = RwSignal::new(1.);
    let visible = RwSignal::new(false);
    let chart = RwSignal::new(Chart {
        detail,
        last,
        theme,
        cursor,
        drag: None,
        touches: vec![],
        tap: None,
        last_tap: None,
        locked: None,
        area: Rect::default(),
        view: Viewport {
            legend: false,
            ..Viewport::new(window_mode(&model, x_key, window.get_untracked()))
        },
        legend: vec![],
        readout,
        hover: None,
        cache: Cache::default(),
        model,
    });
    // Picking a window moves every plot to it, also one the viewer had zoomed.
    Effect::watch(
        move || window.get(),
        move |&window, _, _| {
            chart.update(|c| {
                c.view.home = window_mode(&c.model, x_key, window);
                c.view.reset();
                c.lock(None);
                c.hover(None);
            })
        },
        false,
    );
    // At once too, as a chart drawn later joins those already locked.
    Effect::watch(
        move || cursor.lock.get(),
        move |&lock, _, _| {
            let Some((clock, x)) = lock else { return };
            if chart.with_untracked(|c| c.model.clock() == Some(clock) && c.locked.map(|(own, _)| own) != x) {
                chart.update(|c| c.locked = x.map(|x| (x, None)));
            }
        },
        true,
    );
    let node = NodeRef::<html::Canvas>::new();
    node.on_load(move |el| {
        crate::view::observe(&el, visible);
        let callback = Closure::<dyn Fn()>::new(move || chart.notify());
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref()).unwrap();
        observer.observe(&el);
        let handle = SendWrapper::new((observer, callback));
        on_cleanup(move || handle.0.disconnect());
    });
    let blur = window_event_listener(leptos::ev::blur, move |_| chart.update(Chart::cancel));
    on_cleanup(move || blur.remove());
    let printing = crate::view::printing();
    let fonts = expect_context::<crate::view::Fonts>();
    Effect::new(move |_| {
        if (visible.get() || printing.get())
            && let Some(el) = node.get()
        {
            chart.track();
            fonts.0.track();
            let i = index.get();
            chart.update_untracked(|c| c.draw(&el, i));
        }
    });
    Effect::new(move |_| {
        if visible.get()
            && let Some((start, time)) = clock.get()
        {
            let rate = speed.get();
            let handle = set_interval_with_handle(
                move || {
                    let elapsed = (js_sys::Date::now() - time) * rate / 1000.;
                    let i = chart.with_untracked(|c| report::playback(&c.model, start, elapsed)).min(last);
                    if i == last {
                        clock.set(None)
                    }
                    index.set(i);
                },
                std::time::Duration::from_millis(100),
            )
            .unwrap();
            on_cleanup(move || handle.clear());
        }
    });
    view!{
        <canvas node_ref=node
          on:wheel=move|e|{
            if e.ctrl_key(){
                e.prevent_default();
                chart.update(|c|{
                    let p=[e.offset_x() as f32,e.offset_y() as f32];
                    if c.model.navigable() && c.area.contains(p){
                        c.area.zoom(p,(e.delta_y()*0.003).clamp(-2.,2.).exp(),&mut c.view);
                    }
                })
            }
          }
          on:pointerdown=move|e|chart.update(|c|c.down(&e))
          // The browser starts its own autoscroll on a middle press, which cancels the pan.
          on:mousedown=move|e|if e.button()==1{e.prevent_default()}
          on:auxclick=move|e|if e.button()==1{e.prevent_default()}
          on:pointermove=move|e|chart.update(|c|c.moved(&e))
          on:pointerup=move|e|chart.update(|c|c.up(&e))
          on:pointercancel=move|_|chart.update(Chart::cancel)
          on:pointerleave=move|e|if e.pointer_type()!="touch"{chart.update(Chart::cancel)}
          on:click=move|e|chart.update(|c|{
            if let Some((_,key))=c.legend.iter().find(|(rect,_)|rect.contains([e.offset_x() as f32,e.offset_y() as f32])){c.view.hidden.toggle(*key)}
          })
          on:dblclick=move|_|chart.update(|c|{c.lock(None);c.view.reset()})
        ></canvas>
        <div class="controls">
        {(last>0).then(||{
            let action=move||if clock.get().is_some(){"Pause"}else{"Play"};
            view!{
            <button title=action aria-label=action on:click=move|_|{
                if clock.get_untracked().is_some(){clock.set(None)}else{
                    if index.get_untracked()==last{index.set(0)}
                    clock.set(Some((index.get_untracked(),js_sys::Date::now())));
                }
            }><svg viewBox="0 0 24 24"><path d=move||if clock.get().is_some(){"M7 5v14M17 5v14"}else{"M6 4l13 8-13 8Z"}/></svg></button>
            <button title="Replay" aria-label="Replay" on:click=move|_|{index.set(0);clock.set(Some((0,js_sys::Date::now())));}><svg viewBox="0 0 24 24"><path d="M3 4v6h6M3 10a9 9 0 1 1 2 8"/></svg></button>
            <button title="Latest" aria-label="Latest" on:click=move|_|{clock.set(None);index.set(last);}><svg viewBox="0 0 24 24"><path d="M5 5l10 7-10 7ZM19 5v14"/></svg></button>
            <input aria-label="Playback Position" type="range" min=0 max=last prop:value=move||index.get().to_string() on:input=move|e|{
                clock.set(None);index.set(event_target_value(&e).parse().unwrap_or(0));
            }/>
            <select aria-label="Playback Speed" on:change=move|e|{
                speed.set(event_target_value(&e).parse().unwrap_or(1.));
                if clock.get_untracked().is_some(){clock.set(Some((index.get_untracked(),js_sys::Date::now())))}
            }>{[1,2,5,10,60,600].map(|s|view!{<option value=s>{s}"×"</option>})}</select>
        }})}
        </div>
        {description.map(|d|view!{<p class="description">{d}</p>})}
        {legend(chart, readout, statistics)}
    }.into_any()
}

fn legend(chart: RwSignal<Chart>, readout: RwSignal<Readout>, statistics: dokime_plots::legend::Statistics) -> impl IntoView {
    move || {
        let r = readout.get();
        if r.entries.is_empty() && statistics.rows.is_empty() {
            return None;
        }
        // The app's table: columns for this plot kind and every value with its unit.
        let table = chart.with(|c| dokime_plots::legend::table(&c.model, &r, &statistics));
        let head = std::iter::once("Trace".to_owned()).chain(table.columns).map(|h| view! {<th>{h}</th>}).collect_view();
        let rows = table
            .rows
            .into_iter()
            .enumerate()
            .map(|(i, row)| {
                let off = chart.with(|c| c.view.hidden.contains(i));
                let cells = row
                    .cells
                    .into_iter()
                    .map(|v| view! {<td>{crate::view::quantity(&dokime_presentation::quantity::Quantity::new(v.text, &v.unit))}</td>})
                    .collect_view();
                view! {
                    <tr class:off=off on:click=move|_|chart.update(|c|c.view.hidden.toggle(i))>
                        <td><span class="swatch" style=format!("background:{}", color(row.color))></span>{row.label}</td>
                        {cells}
                    </tr>
                }
            })
            .collect_view();
        Some(view! {
            <div class="card legend"><table>
                <thead><tr>{head}</tr></thead>
                <tbody>{rows}</tbody>
            </table></div>
        })
    }
}
