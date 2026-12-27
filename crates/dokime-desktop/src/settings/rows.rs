// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        h_flex,
        menu::DropdownMenu,
        setting::{SettingGroup, SettingItem, SettingPage},
        v_flex,
    },
    *,
};
use std::rc::Rc;

pub(super) type RowAction = Rc<dyn Fn(&mut Window, &mut App)>;

pub(super) fn page(title: impl Into<SharedString>, rows: Vec<SettingItem>, cx: &App) -> SettingPage {
    // No divider under the title: a section is its title, then its body.
    let header = StyleRefinement::default()
        .border_b_0()
        .mx_4()
        .px_0()
        .pt_5()
        .pb_3()
        .text_xl()
        .font_weight(FontWeight::SEMIBOLD)
        .font_family(crate::fonts::heading(cx));
    SettingPage::new(title).resettable(false).header_style(&header).group(SettingGroup::new().items(rows))
}

pub(super) fn row<E: IntoElement + 'static>(
    title: impl Into<SharedString>, description: impl Into<SharedString>, reset: Option<RowAction>, control: impl Fn(&App) -> E + 'static,
) -> SettingItem {
    let title = title.into();
    let description = description.into();
    let keywords = vec![title.clone(), description.clone()];
    SettingItem::render(move |options, window, cx| {
        let dot = || {
            let dot = div().size(rems(0.4)).flex_shrink_0().rounded_full().bg(cx.theme().primary);
            #[cfg(test)]
            let dot = {
                use gpui_kit::test::TestSupportExt;
                dot.id(SharedString::from(format!("changed-{title}"))).test_support()
            };
            dot
        };
        let heading = h_flex().gap(rems(0.4)).text_size(rems(14. / 15.)).child(title.clone()).children(reset.as_ref().map(|_| dot()));
        #[cfg(test)]
        let heading = {
            use gpui_kit::test::TestSupportExt;
            heading.id(SharedString::from(format!("row-{title}"))).test_support()
        };
        let stacked = options.layout() == Axis::Vertical || window.viewport_size().width < px(920.) || window.rem_size() > px(18.);
        let label = if stacked { v_flex().w_full() } else { v_flex().flex_1() };
        let label = label
            .min_w_0()
            .gap(rems(2. / 15.))
            .child(heading)
            .child(div().text_size(rems(13. / 15.)).text_color(cx.theme().muted_foreground).child(description.clone()));
        let reset = reset.clone().map(|action| {
            Button::new(SharedString::from(format!("reset-{title}")))
                .ghost()
                .xsmall()
                .size(super::control_height(cx))
                .icon(Icon::empty().path("icons/undo-2.svg"))
                .tooltip("Reset to Default")
                .on_click(move |_, w, cx| action(w, cx))
        });
        let body = if stacked { v_flex().items_start().gap_2() } else { h_flex().justify_between().gap_4() };
        body.w_full()
            .min_h(super::row_height(cx))
            .when(options.item_ix() > 0, |row| row.border_t_1().border_color(cx.theme().border).pt_4())
            .child(label)
            .child(h_flex().flex_shrink_0().gap_1().children(reset).child(control(cx)))
    })
    .keywords(keywords)
}

/// Finds `item` by `words` too, besides its title and description.
pub(super) fn also_found_by(mut item: SettingItem, words: &[&'static str]) -> SettingItem {
    let (SettingItem::Item { keywords, .. } | SettingItem::Element { keywords, .. }) = &mut item;
    keywords.extend(words.iter().map(|&word| word.into()));
    item
}

/// A row action as an icon with its name in a tooltip, for actions repeated on every row.
pub(super) fn icon_button(cx: &App, label: &'static str, icon: IconName, action: RowAction) -> Button {
    Button::new(label)
        .ghost()
        .small()
        .size(super::control_height(cx))
        .icon(icon)
        .tooltip(label)
        .accessibility_label(label)
        .on_click(move |_, w, cx| action(w, cx))
}

pub(super) fn button(cx: &App, label: &'static str, action: RowAction) -> Button {
    Button::new(label).small().min_h(super::control_height(cx)).outline().label(label).on_click(move |_, w, cx| action(w, cx))
}

pub(super) fn choice(
    title: &'static str, description: &'static str, current: usize, default: usize, values: &'static [&'static str],
    select: impl Fn(usize) -> RowAction + 'static,
) -> SettingItem {
    row(title, description, (current != default).then(|| select(default)), move |cx| {
        let options = values.iter().enumerate().map(|(i, name)| (*name, i == current, select(i))).collect::<Vec<_>>();
        Button::new(title)
            .small()
            .min_h(super::control_height(cx))
            .outline()
            .label(values[current])
            .dropdown_caret(true)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                options.iter().fold(menu, |menu, (name, checked, pick)| {
                    let pick = pick.clone();
                    menu.item(crate::components::menu_item(*name).checked(*checked).on_click(move |_, w, cx| pick(w, cx)))
                })
            })
    })
}
