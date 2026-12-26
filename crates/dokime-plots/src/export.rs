// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    Color,
    scene::{Align, Primitive, Scene},
};
use resvg::{tiny_skia, usvg};
use std::fmt::Write;

fn ink(c: Color) -> String {
    let [r, g, b, a] = c.to_rgba8();
    format!("rgb({r},{g},{b})\" opacity=\"{}", a as f32 / 255.)
}

pub fn png(scene: &Scene, size: [f32; 2], scale: f32, background: Color, fonts: &[&[u8]]) -> Option<Vec<u8>> {
    let [w, h] = size;
    let a = scene.area;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" height="{h}"><rect width="100%" height="100%" fill="{}"/><clipPath id="area"><rect x="{}" y="{}" width="{}" height="{}"/></clipPath>"#,
        ink(background),
        a.x,
        a.y,
        a.w,
        a.h
    );
    let mut images = vec![];
    for (layer, list) in [&scene.under, &scene.data, &scene.over].iter().enumerate() {
        if layer == 1 {
            svg.push_str(r#"<g clip-path="url(#area)">"#);
        }
        for item in list.iter() {
            match item {
                Primitive::Line { points, .. } | Primitive::Fill { points, .. } => {
                    let style = match item {
                        Primitive::Line { color, width, .. } => format!(r#"fill="none" stroke="{}" stroke-width="{width}""#, ink(*color)),
                        Primitive::Fill { color, .. } => format!(r#"fill="{}""#, ink(*color)),
                        _ => unreachable!(),
                    };
                    write!(svg, r#"<path {style} d=""#).ok()?;
                    let mut op = 'M';
                    for [x, y] in points {
                        if x.is_finite() && y.is_finite() {
                            write!(svg, "{op}{x} {y}").ok()?;
                            op = 'L';
                        } else {
                            op = 'M';
                        }
                    }
                    svg.push_str(r#""/>"#);
                }
                Primitive::Rect { rect: r, color } => {
                    write!(svg, r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#, r.x, r.y, r.w, r.h, ink(*color)).ok()?
                }
                Primitive::Dot { center: [x, y], radius, color } => {
                    write!(svg, r#"<circle cx="{x}" cy="{y}" r="{radius}" fill="{}"/>"#, ink(*color)).ok()?
                }
                Primitive::Image { rect: r, raster } => {
                    write!(
                        svg,
                        r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" xlink:href="{}"/>"#,
                        r.x,
                        r.y,
                        r.w,
                        r.h,
                        images.len()
                    )
                    .ok()?;
                    let mut pix = tiny_skia::Pixmap::new(raster.width, raster.height)?;
                    for (out, pixel) in pix.pixels_mut().iter_mut().zip(raster.rgba.as_chunks::<4>().0) {
                        *out = tiny_skia::ColorU8::from_rgba(pixel[0], pixel[1], pixel[2], pixel[3]).premultiply();
                    }
                    images.push(usvg::ImageKind::PNG(std::sync::Arc::new(pix.encode_png().ok()?)));
                }
                Primitive::Text(t) => {
                    let anchor = match t.horizontal {
                        Align::Start => "start",
                        Align::Center => "middle",
                        Align::End => "end",
                    };
                    let y = t.at[1]
                        + t.size
                            * match t.vertical {
                                Align::Start => 1.,
                                Align::Center => 0.4,
                                Align::End => -0.2,
                            };
                    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
                    let mut label = escape(&t.text);
                    if let Some((unit, color)) = &t.unit {
                        label.push_str(&format!(r#" <tspan fill="{}">{}</tspan>"#, ink(*color), escape(unit)));
                    }
                    write!(
                        svg,
                        r#"<text x="{}" y="{y}" text-anchor="{anchor}" font-size="{}" fill="{}">{label}</text>"#,
                        t.at[0],
                        t.size,
                        ink(t.color)
                    )
                    .ok()?;
                }
            }
        }
        if layer == 1 {
            svg.push_str("</g>");
        }
    }
    svg.push_str("</svg>");
    let mut options = usvg::Options::default();
    for font in fonts {
        options.fontdb_mut().load_font_data(font.to_vec());
    }
    // Text names no family, so it takes the default one: the caller's first font, whatever its
    // file calls itself; the others draw the characters it lacks.
    if let Some(family) = options.fontdb.faces().next().and_then(|face| face.families.first()).map(|(name, _)| name.clone()) {
        options.font_family = family;
    }
    options.image_href_resolver.resolve_string = Box::new(move |id, _| images.get(id.parse::<usize>().ok()?).cloned());
    let tree = usvg::Tree::from_str(&svg, &options).ok()?;
    let mut pix = tiny_skia::Pixmap::new((w * scale).round() as u32, (h * scale).round() as u32)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale), &mut pix.as_mut());
    pix.encode_png().ok()
}
