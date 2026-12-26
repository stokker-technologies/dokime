// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

//! The fonts an organization pack brings, over the bundled Roboto family.

use base64::Engine;
use gpui_kit::{App, Global, SharedString};
use std::borrow::Cow;

type Bytes = Cow<'static, [u8]>;

const BODY: &str = "Roboto";
const HEADING: &str = "Roboto Slab";
const MONO: &str = "Roboto Mono";
pub(crate) const BODY_FILE: &[u8] = include_bytes!("../fonts/roboto.ttf");

#[derive(Clone)]
pub(crate) struct Fonts {
    pub body: SharedString,
    pub heading: SharedString,
    pub mono: SharedString,
    /// The body font's file, which an exported plot draws its text with.
    pub body_file: Bytes,
}

impl Global for Fonts {}

/// A font file: the family a stylesheet calls it, and the names the file itself gives.
#[derive(Clone)]
struct Face {
    family: String,
    names: Vec<String>,
    file: Bytes,
}

/// The app's fonts, loaded once: the installed pack's, or the bundled ones where it has none that work.
pub(crate) fn install(cx: &mut App) -> Fonts {
    if let Some(fonts) = cx.try_global::<Fonts>() {
        return fonts.clone();
    }
    let mut faces = bundled();
    cx.text_system().add_fonts(faces.iter().map(|face| face.file.clone()).collect()).expect("load bundled fonts");
    let mut fonts = Fonts {
        body: BODY.into(),
        heading: HEADING.into(),
        mono: MONO.into(),
        body_file: faces[0].file.clone(),
    };
    if let Some(pack) = crate::organization::installed_appearance() {
        faces.extend(embedded(&pack.css).into_iter().filter(|face| {
            cx.text_system()
                .add_fonts(vec![face.file.clone()])
                .inspect_err(|error| tracing::warn!(family = face.family, %error, "an organization font could not be loaded"))
                .is_ok()
        }));
        let loaded = cx.text_system().all_font_names();
        let tokens = crate::theme::tokens(&pack.css, false);
        if let Some((name, file)) = resolve("brand-font-sans", &tokens, &faces, &loaded) {
            fonts.body = name.into();
            fonts.body_file = file.unwrap_or(fonts.body_file);
        }
        if let Some((name, _)) = resolve("brand-font-heading", &tokens, &faces, &loaded) {
            fonts.heading = name.into();
        }
        if let Some((name, _)) = resolve("brand-font-mono", &tokens, &faces, &loaded) {
            fonts.mono = name.into();
        }
    }
    cx.set_global(fonts.clone());
    fonts
}

pub(crate) fn heading(cx: &App) -> SharedString {
    cx.try_global::<Fonts>().map_or_else(|| HEADING.into(), |fonts| fonts.heading.clone())
}

fn bundled() -> Vec<Face> {
    let face = |name: &str, file: &'static [u8]| Face {
        family: name.into(),
        names: vec![name.into()],
        file: file.into(),
    };
    vec![
        face(BODY, BODY_FILE),
        face(MONO, include_bytes!("../fonts/roboto-mono.ttf")),
        face(HEADING, include_bytes!("../fonts/roboto-slab.ttf")),
    ]
}

/// Every usable face a stylesheet embeds. A face without Latin letters only complements another and is left
/// to the system's own fallback; the bundled families are already loaded in full.
fn embedded(css: &str) -> Vec<Face> {
    let quoted = |text: &str| text.trim().trim_matches(['"', '\'']).to_owned();
    css.split("@font-face")
        .skip(1)
        .filter_map(|rule| {
            let body = rule.split_once('{')?.1.split_once('}')?.0;
            let family = body.split(';').find_map(|line| line.trim().strip_prefix("font-family")?.trim_start().strip_prefix(':'))?;
            let family = quoted(family);
            if [BODY, HEADING, MONO].contains(&family.as_str()) {
                return None;
            }
            let read = || {
                let data = body.split_once("data:font/woff2;base64,").ok_or("no embedded WOFF2 file")?.1;
                let data = data.split(['"', '\'', ')']).next().unwrap_or_default();
                let data = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "invalid Base64")?;
                let file = wuff::decompress_woff2(&data).map_err(|_| "invalid WOFF2")?;
                let font = ttf_parser::Face::parse(&file, 0).map_err(|_| "invalid font tables")?;
                if font.glyph_index('A').is_none() {
                    return Ok(None);
                }
                // The widest grouping first, as the platforms list a family.
                let names = [ttf_parser::name_id::WWS_FAMILY, ttf_parser::name_id::TYPOGRAPHIC_FAMILY, ttf_parser::name_id::FAMILY]
                    .into_iter()
                    .flat_map(|id| font.names().into_iter().filter(move |name| name.name_id == id).filter_map(|name| name.to_string()))
                    .collect();
                Ok::<_, &str>(Some(Face {
                    family: family.clone(),
                    names,
                    file: file.into(),
                }))
            };
            read().inspect_err(|error| tracing::warn!(family, error, "an organization font could not be read")).ok().flatten()
        })
        .collect()
}

/// The first family in a pack's font stack that the system lists, with its file where the app loaded it.
fn resolve(
    token: &str, tokens: &std::collections::HashMap<String, String>, faces: &[Face], loaded: &[String],
) -> Option<(String, Option<Bytes>)> {
    let mut stack = tokens.get(token)?.clone();
    // A stack may lead on to another, as the heading's does to the body's; the innermost reference holds no other.
    for _ in 0..8 {
        let Some(start) = stack.rfind("var(") else { break };
        let Some((reference, after)) = stack[start + 4..].split_once(')') else { break };
        let (name, fallback) = reference.split_once(',').unwrap_or((reference, ""));
        let value = tokens.get(name.trim().trim_start_matches("--")).map_or(fallback, String::as_str);
        stack = format!("{}{value}{after}", &stack[..start]);
    }
    for family in stack.split(',').map(|family| family.trim().trim_matches(['"', '\''])) {
        let listed = |name: &str| loaded.iter().find(|listed| listed.eq_ignore_ascii_case(name)).cloned();
        let mut own: Vec<_> = faces.iter().filter(|face| face.family.eq_ignore_ascii_case(family)).collect();
        if own.is_empty() {
            if let Some(name) = listed(family) {
                return Some((name, None));
            }
            continue;
        }
        // One file draws an exported plot's text, so it is the upright face nearest the regular weight.
        own.sort_by_key(|face| {
            ttf_parser::Face::parse(&face.file, 0)
                .map_or((true, u16::MAX), |font| (font.is_italic(), font.weight().to_number().abs_diff(400)))
        });
        if let Some(found) = own.iter().find_map(|face| Some((face.names.iter().find_map(|name| listed(name))?, Some(face.file.clone())))) {
            return Some(found);
        }
        tracing::warn!(family, "an organization font is not listed by the system");
    }
    tracing::warn!(token, stack, "no organization font matches; using the bundled one");
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_font_is_found_by_the_name_inside_its_file() {
        // Roboto Mono under another CSS name stands in for a pack font whose file is named differently.
        let woff2 = include_bytes!("../../../assets/organization/fonts/roboto-mono-latin-wght-normal.woff2");
        let data = base64::engine::general_purpose::STANDARD.encode(woff2);
        let css = format!(
            "@font-face{{font-family: 'Lunar Sans'; font-weight: 400; src: url(\"data:font/woff2;base64,{data}\") format('woff2')}}
             @font-face{{font-family:\"Cut Short\";src:url(\"data:font/woff2;base64,{}\")}}
             @font-face{{font-family:\"Not a Font\";src:url(\"data:font/woff2;base64,AAEC/w==\")}}
             @font-face{{font-family:\"No File\";src:local(\"Arial\")}}
             :root{{--brand-font-sans:\"Lunar Sans\", sans-serif;--brand-font-heading:\"Cut Short\", var(--brand-font-sans);
             --brand-font-mono:\"Not a Font\", monospace;--bundled:\"Roboto\";--fallback:var( --missing, var(--absent, \"lunar sans\"));--system:\"Nowhere\", \"Segoe UI\"}}",
            &data[..data.len() / 2 / 4 * 4]
        );
        let mut faces = bundled();
        faces.extend(embedded(&css));
        assert_eq!(faces.iter().skip(3).map(|face| face.family.as_str()).collect::<Vec<_>>(), ["Lunar Sans"]);
        let tokens = crate::theme::tokens(&css, false);
        let name = |token| resolve(token, &tokens, &faces, &[BODY.into(), MONO.into()]);
        let (body, file) = name("brand-font-sans").unwrap();
        assert_eq!(body, MONO);
        assert!(ttf_parser::Face::parse(&file.unwrap(), 0).is_ok());
        assert_eq!(name("brand-font-heading").unwrap().0, MONO, "a broken face gives way to the next in the stack");
        assert!(name("brand-font-mono").is_none());
        assert_eq!(name("bundled").unwrap().0, BODY);
        assert_eq!(name("fallback").unwrap().0, MONO);
        assert_eq!(resolve("system", &tokens, &faces, &["Segoe UI".into()]), Some(("Segoe UI".into(), None)));
        assert!(resolve("brand-font-sans", &tokens, &faces, &[]).is_none(), "a font the system does not list is not used");
    }
}
