// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use std::borrow::Cow;

use gpui_kit::{
    App, Hsla,
    component::{Theme, ThemeMode},
    px, rgb,
};

pub fn install(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../fonts/roboto.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/roboto-mono.ttf")),
            Cow::Borrowed(include_bytes!("../fonts/roboto-slab.ttf")),
        ])
        .expect("load bundled fonts");

    Theme::update(cx, |theme| {
        theme.font_family = "Roboto".into();
        theme.mono_font_family = "Roboto Mono".into();
        theme.radius = px(2.);
        theme.radius_lg = px(2.);
        let dark = theme.mode == ThemeMode::Dark;
        let color = |light, night| Hsla::from(rgb(if dark { night } else { light }));
        let c = &mut theme.colors;
        c.background = color(0xefecdf, 0x111111);
        c.foreground = color(0x161616, 0xddd9c8);
        c.primary = c.foreground;
        c.primary_foreground = c.background;
        c.primary_hover = c.primary.opacity(0.88);
        c.primary_active = c.primary.opacity(0.8);
        c.secondary = color(0xd9d4be, 0x1a1a1a);
        c.secondary_foreground = c.foreground;
        c.secondary_hover = c.secondary.opacity(0.8);
        c.secondary_active = c.secondary;
        c.muted = c.secondary;
        c.muted_foreground = c.foreground.opacity(0.7);
        c.accent = c.secondary;
        c.accent_foreground = c.foreground;
        c.popover = c.background;
        c.popover_foreground = c.foreground;
        c.border = c.foreground.opacity(0.21);
        c.input = c.foreground.opacity(0.3);
        c.ring = color(0x8b6a32, 0xd0aa63);
        c.caret = c.foreground;
        c.selection = c.accent;
        c.link = color(0x8f4128, 0xc9714f);
        c.danger = color(0xa6463f, 0xdc7770);
        c.success = color(0x5f6842, 0xa7b178);
        c.warning = color(0x7a5a28, 0xd0aa63);
        c.info = color(0x6b6557, 0xb7ae9a);
        c.sidebar = c.background;
        c.sidebar_foreground = c.foreground;
        c.sidebar_border = c.border;
        c.sidebar_accent = c.accent;
        c.sidebar_accent_foreground = c.foreground;
    });
}
