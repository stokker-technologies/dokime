// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::{DropdownMenu, PopupMenuItem},
        setting::{SettingGroup, SettingItem, SettingPage},
        v_flex,
    },
    *,
};
use std::rc::Rc;

pub(super) type RowAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) fn page(title: impl Into<SharedString>, rows: Vec<SettingItem>) -> SettingPage {
    let header =
        StyleRefinement::default().mx_4().px_0().pt_5().pb_3().text_xl().font_weight(FontWeight::MEDIUM).font_family("Roboto Slab");
    SettingPage::new(title).resettable(false).header_style(&header).group(SettingGroup::new().items(rows))
}

pub(super) fn row<E: IntoElement + 'static>(
    title: impl Into<SharedString>, description: impl Into<SharedString>, reset: Option<RowAction>, control: impl Fn() -> E + 'static,
) -> SettingItem {
    let title = title.into();
    let description = description.into();
    let keywords = vec![title.clone(), description.clone()];
    SettingItem::render(move |options, window, cx| {
        let dot = || {
            let dot = div().size(px(6.)).rounded_full().bg(cx.theme().primary);
            #[cfg(test)]
            let dot = {
                use gpui_kit::test::TestSupportExt;
                dot.id(SharedString::from(format!("changed-{title}"))).test_support()
            };
            dot
        };
        let heading = h_flex().gap_2().child(title.clone()).children(reset.as_ref().map(|_| dot()));
        #[cfg(test)]
        let heading = {
            use gpui_kit::test::TestSupportExt;
            heading.id(SharedString::from(format!("row-{title}"))).test_support()
        };
        let stacked = options.layout() == Axis::Vertical || window.viewport_size().width < px(920.);
        let label = if stacked { v_flex().w_full() } else { v_flex().flex_1() };
        let label = label
            .min_w_0()
            .gap_1()
            .child(heading)
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(description.clone()));
        let reset = reset.clone().map(|action| {
            Button::new(SharedString::from(format!("reset-{title}")))
                .ghost()
                .small()
                .icon(Icon::empty().path("icons/undo-2.svg"))
                .tooltip("Reset to Default")
                .on_click(move |_, w, cx| action(w, cx))
        });
        let body = if stacked { v_flex().items_start().gap_2() } else { h_flex().justify_between().gap_4() };
        body.w_full().child(label).child(h_flex().gap_1().children(reset).child(control()))
    })
    .keywords(keywords)
}

pub(super) fn button(label: &'static str, action: RowAction) -> Button {
    Button::new(label).small().outline().label(label).on_click(move |_, w, cx| action(w, cx))
}

pub(super) fn choice(
    title: &'static str, description: &'static str, current: usize, default: usize, values: &'static [&'static str],
    select: impl Fn(usize) -> RowAction + 'static,
) -> SettingItem {
    row(title, description, (current != default).then(|| select(default)), move || {
        let options = values.iter().enumerate().map(|(i, name)| (*name, i == current, select(i))).collect::<Vec<_>>();
        Button::new(title).small().outline().label(values[current]).dropdown_caret(true).dropdown_menu_with_anchor(
            Anchor::TopRight,
            move |menu, _, _| {
                options.iter().fold(menu, |menu, (name, checked, pick)| {
                    let pick = pick.clone();
                    menu.item(PopupMenuItem::new(*name).checked(*checked).on_click(move |_, w, cx| pick(w, cx)))
                })
            },
        )
    })
}
