// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{
    App, Hsla,
    component::{Theme, ThemeMode},
    px, rgb,
};

pub fn install(cx: &mut App) {
    let fonts = crate::fonts::install(cx);
    Theme::update(cx, |theme| {
        theme.font_family = fonts.body;
        theme.mono_font_family = fonts.mono;
        theme.radius = px(2.);
        theme.radius_lg = px(2.);
        // A visible scrollbar tells the operator there is more below, on touch and desktop alike.
        theme.scrollbar_mode = gpui_kit::base::ScrollbarMode::Always;
        let dark = theme.mode == ThemeMode::Dark;
        let color = |light, night| Hsla::from(rgb(if dark { night } else { light }));
        let plot = if dark { dokime_plots::Theme::dark() } else { dokime_plots::Theme::light() };
        let c = &mut theme.colors;
        c.background = color(0xefecdf, 0x111111);
        c.foreground = crate::plots::hsla(plot.foreground);
        c.primary = c.foreground;
        c.primary_foreground = c.background;
        c.primary_hover = c.primary.opacity(0.88);
        c.primary_active = c.primary.opacity(0.8);
        c.secondary = color(0xd9d4be, 0x1a1a1a);
        c.secondary_foreground = c.foreground;
        c.secondary_hover = c.secondary.opacity(0.8);
        c.secondary_active = c.secondary;
        c.muted = c.secondary;
        c.muted_foreground = crate::plots::hsla(plot.muted);
        c.accent = c.secondary;
        c.accent_foreground = c.foreground;
        let card = c.background;
        c.popover = card;
        c.popover_foreground = c.foreground;
        c.border = c.foreground.opacity(0.21);
        c.input = c.foreground.opacity(0.3);
        c.ring = color(0x8b6a32, 0xd0aa63);
        c.caret = c.foreground;
        c.selection = c.accent;
        c.link = color(0x8f4128, 0xc9714f);
        c.danger = color(0xa6463f, 0xdc7770);
        c.success = color(0x5f6842, 0xa7b178);
        c.warning = crate::plots::hsla(plot.warning);
        c.info = color(0x6b6557, 0xb7ae9a);
        c.chart_grid = crate::plots::hsla(plot.grid);
        c.chart_1 = crate::plots::hsla(plot.trace(0));
        c.chart_2 = crate::plots::hsla(plot.trace(1));
        c.chart_3 = crate::plots::hsla(plot.trace(2));
        c.chart_4 = crate::plots::hsla(plot.trace(3));
        c.chart_5 = crate::plots::hsla(plot.trace(4));
        // An installed organization pack restyles the app with its own theme tokens.
        if let Some(pack) = crate::organization::installed_appearance() {
            let tokens = tokens(&pack.css, dark);
            let set = |name: &str, slot: &mut Hsla| {
                if let Some(color) = tokens.get(name).and_then(|v| parse(v, &tokens)) {
                    *slot = color
                }
            };
            set("background", &mut c.background);
            set("foreground", &mut c.foreground);
            set("primary", &mut c.primary);
            set("primary-foreground", &mut c.primary_foreground);
            set("secondary", &mut c.secondary);
            set("muted-foreground", &mut c.muted_foreground);
            set("border", &mut c.border);
            set("input", &mut c.input);
            set("ring", &mut c.ring);
            set("link", &mut c.link);
            set("destructive", &mut c.danger);
            set("success", &mut c.success);
            set("warning", &mut c.warning);
            set("info", &mut c.info);
            set("chart-1", &mut c.chart_1);
            set("chart-2", &mut c.chart_2);
            set("chart-3", &mut c.chart_3);
            set("chart-4", &mut c.chart_4);
            set("chart-5", &mut c.chart_5);
            c.primary_hover = c.primary.opacity(0.88);
            c.primary_active = c.primary.opacity(0.8);
            c.secondary_foreground = c.foreground;
            c.secondary_hover = c.secondary.opacity(0.8);
            c.secondary_active = c.secondary;
            c.muted = c.secondary;
            c.accent = c.secondary;
            c.accent_foreground = c.foreground;
            c.caret = c.foreground;
            if let Some(radius) = tokens.get("brand-radius").and_then(|v| v.strip_suffix("px")).and_then(|v| v.trim().parse::<f32>().ok()) {
                theme.radius = px(radius);
                theme.radius_lg = px(radius);
            }
        }
        let c = &mut theme.colors;
        c.accordion = card;
        c.table = card;
        c.table_even = card;
        c.list = card;
        c.list_even = card;
        c.tab_active = card;
        c.group_box = card;
        c.title_bar = card;
        c.status_bar = card;
        c.button = card;
        c.switch_thumb = card;
        c.table_head = c.background;
        c.table_foot = c.background;
        c.list_head = c.background;
        c.tab = c.background;
        c.tab_bar = c.background;
        c.tab_bar_segmented = c.background;
        c.description_list_label = c.background;
        c.table_foot_foreground = c.foreground;
        c.tab_active_foreground = c.foreground;
        c.group_box_foreground = c.foreground;
        c.button_foreground = c.foreground;
        c.slider_thumb = c.foreground;
        c.list_highlight_foreground = c.foreground;
        c.table_head_foreground = c.muted_foreground;
        c.tab_foreground = c.muted_foreground;
        c.description_list_label_foreground = c.muted_foreground;
        c.table_row_border = c.border;
        c.title_bar_border = c.border;
        c.status_bar_border = c.border;
        c.window_border = c.border;
        c.scrollbar_thumb = c.border;
        c.switch = c.border;
        c.slider_bar = c.border;
        c.table_hover = c.foreground.opacity(0.07);
        c.list_hover = c.foreground.opacity(0.07);
        c.button_hover = c.foreground.opacity(0.07);
        c.skeleton = c.foreground.opacity(0.07);
        c.table_active = c.secondary;
        c.list_active = c.secondary;
        c.button_active = c.secondary;
        c.table_active_border = c.input;
        c.list_active_border = c.input;
        c.scrollbar_thumb_hover = c.input;
        c.scrollbar = card.opacity(0.);
        // A darker scrim, so a dialog stands clear of the page behind it in both themes.
        c.overlay = color(0x161616, 0x000000).opacity(0.65);
        c.sidebar = c.background;
        c.sidebar_foreground = c.foreground;
        c.sidebar_border = c.border;
        c.sidebar_accent = c.accent;
        c.sidebar_accent_foreground = c.foreground;
        // Code takes the app's own colours, so files and code blocks sit in either theme.
        let syntax = &mut std::sync::Arc::make_mut(&mut theme.highlight_theme).style.syntax;
        let style = |color: Hsla| serde_json::from_value(serde_json::json!({ "color": color })).ok();
        for slot in [&mut syntax.property, &mut syntax.tag, &mut syntax.type_, &mut syntax.function, &mut syntax.keyword] {
            *slot = style(c.ring);
        }
        for slot in [&mut syntax.string, &mut syntax.string_escape, &mut syntax.string_special] {
            *slot = style(c.success);
        }
        for slot in [&mut syntax.number, &mut syntax.boolean, &mut syntax.constant, &mut syntax.attribute] {
            *slot = style(c.link);
        }
        for slot in [&mut syntax.comment, &mut syntax.comment_doc, &mut syntax.punctuation, &mut syntax.operator] {
            *slot = style(c.muted_foreground);
        }
        syntax.punctuation_bracket = syntax.punctuation;
        syntax.punctuation_delimiter = syntax.punctuation;
        syntax.punctuation_special = syntax.punctuation;
    });
}

/// The custom properties a stylesheet sets for one theme: `:root` for light, then `.dark` over it
/// for dark, later declarations winning, as a browser resolves them for the report.
pub(crate) fn tokens(css: &str, dark: bool) -> std::collections::HashMap<String, String> {
    let mut tokens = std::collections::HashMap::new();
    let mut rest = css;
    let mut blocks = Vec::new();
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else { break };
        let selector = rest[..open].rsplit(['}', ';']).next().unwrap_or_default().trim().to_owned();
        blocks.push((selector, &rest[open + 1..open + close]));
        rest = &rest[open + close + 1..];
    }
    let is_dark = |selector: &str| selector.contains(".dark") || selector.contains("data-theme=\"dark\"");
    for pass in [false, true] {
        if pass && !dark {
            break;
        }
        for (selector, body) in &blocks {
            if (pass && !is_dark(selector)) || (!pass && !selector.contains(":root")) {
                continue;
            }
            for declaration in body.split(';') {
                if let Some((name, value)) = declaration.trim().split_once(':')
                    && let Some(name) = name.trim().strip_prefix("--")
                {
                    tokens.insert(name.to_owned(), value.trim().to_owned());
                }
            }
        }
    }
    tokens
}

/// A token's colour: `#rgb`, `#rrggbb`, `transparent`, `var(--x)` or `color-mix(in srgb, a p%, b)`.
fn parse(value: &str, tokens: &std::collections::HashMap<String, String>) -> Option<Hsla> {
    let value = value.trim();
    if value == "transparent" {
        return Some(gpui_kit::transparent_black());
    }
    if let Some(name) = value.strip_prefix("var(--").and_then(|v| v.strip_suffix(')')) {
        return parse(tokens.get(name.trim())?, tokens);
    }
    if let Some(hex) = value.strip_prefix('#') {
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            6 => hex.to_owned(),
            _ => return None,
        };
        return u32::from_str_radix(&hex, 16).ok().map(|v| Hsla::from(rgb(v)));
    }
    let inner = value.strip_prefix("color-mix(in srgb,")?.strip_suffix(')')?;
    let (first, second) = inner.split_once(',')?;
    let (first, share) = first.trim().rsplit_once(' ')?;
    let share = share.strip_suffix('%')?.parse::<f32>().ok()? / 100.;
    let (a, b) = (parse(first, tokens)?.to_rgb(), parse(second, tokens)?.to_rgb());
    let mix = |x: f32, y: f32| x * share + y * (1. - share);
    Some(Hsla::from(gpui_kit::Rgba {
        r: mix(a.r, b.r),
        g: mix(a.g, b.g),
        b: mix(a.b, b.b),
        a: mix(a.a, b.a),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_tokens_resolve_per_theme_with_mixes() {
        let css = ":root{--background:#ffffff;--border:color-mix(in srgb, #000000 50%, transparent)}\n.dark,[data-theme=\"dark\"]{--background:#000}";
        let light = tokens(css, false);
        assert_eq!(parse(&light["background"], &light), Some(Hsla::from(rgb(0xffffff))));
        let border = parse(&light["border"], &light).unwrap().to_rgb();
        assert!((border.a - 0.5).abs() < 0.01 && border.r < 0.01);
        let dark = tokens(css, true);
        assert_eq!(parse(&dark["background"], &dark), Some(Hsla::from(rgb(0x000000))));
        assert!(dark.contains_key("border"));
    }
}
