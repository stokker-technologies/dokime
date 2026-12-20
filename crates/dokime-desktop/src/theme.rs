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
    });
}
