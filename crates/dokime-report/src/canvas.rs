// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! Paint renderer-neutral scenes at the browser's current pixel density.

use dokime_plots::{
    Color, Mode, Plot, Theme, Viewport,
    scene::{self, Align, Cache, Frame, Primitive, Rect},
};
use dokime_presentation::report;
use leptos::{html, prelude::*};
use send_wrapper::SendWrapper;
use wasm_bindgen::{Clamped, JsCast, prelude::Closure};
use web_sys::{CanvasRenderingContext2d as Context, HtmlCanvasElement, ImageData, ResizeObserver};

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
                let _ = ctx.fill_text(&t.text, t.at[0].into(), t.at[1].into());
            }
        }
    }
}

struct Chart {
    model: Plot,
    view: Viewport,
    theme: Theme,
    area: Rect,
    legend: Vec<(Rect, usize)>,
    hover: Option<[f32; 2]>,
    cache: Cache,
}

impl Chart {
    fn draw(&mut self, canvas: &HtmlCanvasElement, index: usize) {
        let scale = window().device_pixel_ratio();
        let w = canvas.client_width() as f32;
        let h = canvas.client_height() as f32;
        if w < 1. || h < 1. {
            return;
        }
        match &mut self.model {
            Plot::Xy(x) => x.shown_until = Some(index + 1),
            Plot::GridChart(g) => g.selected = index,
            _ => (),
        }
        let scene = scene::build(Frame {
            plot: &self.model,
            viewport: &mut self.view,
            size: [w - 14., h],
            scale: scale as f32,
            theme: &self.theme,
            hover: self.hover,
            lag: None,
            cache: &mut self.cache,
        });
        self.area = scene.area;
        self.legend = scene.legend;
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
    }
}

pub fn plot(model: Plot, theme: Theme) -> AnyView {
    let last = report::samples(&model).saturating_sub(1);
    let index = RwSignal::new(last);
    let clock = RwSignal::new(None::<(usize, f64)>);
    let speed = RwSignal::new(1.);
    let visible = RwSignal::new(false);
    let chart = RwSignal::new(Chart {
        model,
        theme,
        area: Rect::default(),
        view: Viewport::new(Mode::Fit),
        legend: vec![],
        hover: None,
        cache: Cache::default(),
    });
    let node = NodeRef::<html::Canvas>::new();
    node.on_load(move |el| {
        crate::view::observe(&el, visible);
        let callback = Closure::<dyn Fn()>::new(move || chart.notify());
        let observer = ResizeObserver::new(callback.as_ref().unchecked_ref()).unwrap();
        observer.observe(&el);
        let handle = SendWrapper::new((observer, callback));
        on_cleanup(move || handle.0.disconnect());
    });
    let printing = crate::view::printing();
    Effect::new(move |_| {
        if (visible.get() || printing.get())
            && let Some(el) = node.get()
        {
            chart.track();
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
            e.prevent_default();
            chart.update(|c|{
                let r=c.area;
                let factor=(e.delta_y()*0.002).clamp(-1.,1.).exp();
                c.view.zoom(((e.offset_x() as f32-r.x)/r.w).into(),(1.-(e.offset_y() as f32-r.y)/r.h).into(),factor,factor);
            });
          }
          on:mousemove=move|e|chart.update(|c|{
            if e.buttons()==1{c.view.pan((e.movement_x() as f32/c.area.w).into(),(e.movement_y() as f32/c.area.h).into());}
            c.hover=Some([e.offset_x() as f32,e.offset_y() as f32]);
          })
          on:mouseleave=move|_|chart.update(|c|c.hover=None)
          on:click=move|e|chart.update(|c|{
            if let Some((_,key))=c.legend.iter().find(|(rect,_)|rect.contains([e.offset_x() as f32,e.offset_y() as f32])){c.view.hidden.toggle(*key)}
          })
          on:dblclick=move|_|chart.update(|c|c.view.reset())
        ></canvas>
        <div class="controls">
        {(last>0).then(||view!{
            <button on:click=move|_|{
                if clock.get_untracked().is_some(){clock.set(None)}else{
                    if index.get_untracked()==last{index.set(0)}
                    clock.set(Some((index.get_untracked(),js_sys::Date::now())));
                }
            }>{move||if clock.get().is_some(){"Ⅱ Pause"}else{"▶ Play"}}</button>
            <input type="range" min=0 max=last prop:value=move||index.get().to_string() on:input=move|e|{
                clock.set(None);index.set(event_target_value(&e).parse().unwrap_or(0));
            }/>
            <select aria-label="Playback Speed" on:change=move|e|{
                speed.set(event_target_value(&e).parse().unwrap_or(1.));
                if clock.get_untracked().is_some(){clock.set(Some((index.get_untracked(),js_sys::Date::now())))}
            }>{[1,2,5,10,60,600].map(|s|view!{<option value=s>{s}"×"</option>})}</select>
        })}
        <button on:click=move|_|chart.update(|c|c.view.reset())>"↺ Reset View"</button>
        </div>
    }.into_any()
}
