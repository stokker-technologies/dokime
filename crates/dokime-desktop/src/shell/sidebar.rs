// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

#[path = "../cycles/tree.rs"]
mod tree;

use super::Shell;
pub(super) use crate::cycles::open_cycles as cycles;
use crate::settings_page::row_height;
use crate::{
    route::{Command, Route},
    settings_page::file::Theme,
};
use component::scroll::ScrollableElement as _;
use component::{
    ActiveTheme, Icon, Selectable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::DropdownMenu,
    v_flex,
};
use dokime_client_internal::CycleSummary;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
pub(super) use tree::Tree;
use tree::slot;

pub fn label(cycle: &CycleSummary) -> String {
    cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|label| !label.is_empty()).unwrap_or_else(|| "Untitled Cycle".into())
}

impl Shell {
    pub(super) fn sidebar(&self, collapsed: bool, cx: &Context<Self>) -> impl IntoElement {
        let current = &self.history.current;
        let unread = self.session.read(cx).inbox.read(cx).unread();
        let theme = self.settings.read(cx).personal.theme;
        let choices = [(Theme::System, "System"), (Theme::Light, "Light"), (Theme::Dark, "Dark")];
        // Library and Cycles head the sidebar, so their names are a step larger than the rest.
        let row = |id: &'static str, name: &'static str, icon: Icon, large: bool| {
            Button::new(id)
                .ghost()
                .small()
                .w_full()
                .h(row_height(cx))
                .when(!collapsed, |b| b.pl(slot(cx) + px(4.)))
                .pr_2()
                .accessibility_label(id)
                .child(icon.small().text_color(cx.theme().muted_foreground))
                .when(collapsed, |b| b.tooltip(id))
                .when(!collapsed, |b| {
                    b.child(div().ml_1().flex_1().when(large, |d| d.text_base()).when(!large, |d| d.text_sm()).child(name))
                })
        };
        let nav = |name, icon, command, active, large| {
            row(name, name, Icon::new(icon), large).selected(active).on_click(cx.listener(move |this, _, w, cx| {
                this.close_drawer(w, cx);
                this.run_command(&command, w, cx);
            }))
        };
        let owner = cx.weak_entity();
        let theme_row = row("Theme", choices[theme as usize].1, Icon::empty().path("icons/sun-moon.svg"), false)
            .when(!collapsed, |b| b.child(div().text_xs().text_color(cx.theme().muted_foreground).child("Theme")))
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                choices.into_iter().fold(menu, |menu, (choice, name)| {
                    let owner = owner.clone();
                    menu.item(crate::components::menu_item(name).checked(choice == theme).on_click(move |_, w, cx| {
                        let _ = owner.update(cx, |this, cx| this.run_command(&Command::SetTheme(choice), w, cx));
                    }))
                })
            });
        let top = v_flex()
            .id("sidebar-pages")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p_2()
            .gap_1()
            .child(nav("Library", IconName::Library, Command::OpenLibrary, matches!(current, Route::Library | Route::Test(_)), true))
            .when(collapsed, |top| top.child(nav("Cycles", IconName::ListChecks, Command::OpenCycles, *current == Route::Cycles, true)))
            .when(!collapsed, |top| top.child(self.cycle_tree(cx)));
        let footer = v_flex()
            .flex_shrink_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .p_2()
            .gap_1()
            .child(
                nav("Notifications", IconName::Bell, Command::OpenNotifications, *current == Route::Notifications, false)
                    .when(unread > 0 && !collapsed, |b| {
                        b.child(div().px_1p5().rounded_full().bg(cx.theme().muted).text_xs().child(unread.to_string()))
                    }),
            )
            .child(theme_row)
            .child(nav("Settings", IconName::Settings, Command::Settings(None), false, false));
        v_flex()
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .when(collapsed, |s| s.w(row_height(cx) + cx.theme().font_size + px(1.)))
            .when(!collapsed, |s| s.w_full())
            .child(top)
            .child(footer)
    }
}
