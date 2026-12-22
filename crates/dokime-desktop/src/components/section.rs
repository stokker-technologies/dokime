// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use component::{ActiveTheme, Icon, Sizable, h_flex, v_flex};
use gpui_kit::{assets::IconName, *};
pub struct Section {
    pub title: SharedString,
    pub subtitle: SharedString,
    pub actions: Vec<AnyElement>,
    pub body: AnyElement,
}

impl Section {
    pub fn render(self, cx: &App) -> Div {
        v_flex().gap_4().child(heading(self.title, self.subtitle, self.actions, cx)).child(self.body)
    }
}

/// A page or section title: every view titles itself in this one style.
pub fn title(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xl().font_family(crate::fonts::heading(cx)).font_weight(FontWeight::SEMIBOLD).child(text.into())
}

/// The line height of a row whose texts share a baseline.
const LINE: f32 = 1.5;

/// A line of text in a row aligned to its bottom, `size` rems tall.
#[derive(Clone)]
pub struct Line {
    pub family: SharedString,
    pub weight: FontWeight,
    pub size: f32,
}

impl Line {
    /// How far the text's baseline sits above the bottom of its line.
    fn drop(&self, cx: &App) -> Pixels {
        let size = cx.theme().font_size * self.size;
        let text = cx.text_system();
        let id = text.resolve_font(&Font {
            weight: self.weight,
            ..font(self.family.clone())
        });
        // The platforms disagree on the descent's sign, so it is taken as a distance here.
        let descent = text.descent(id, size).abs();
        (size * LINE - text.ascent(id, size) + descent) / 2.
    }

    fn render(&self, text: SharedString) -> Div {
        div().font_family(self.family.clone()).font_weight(self.weight).text_size(rems(self.size)).line_height(relative(LINE)).child(text)
    }

    /// `text` in a line of its own, raised so that its baseline meets this one's in a row
    /// aligned to its bottom.
    pub fn beside(&self, line: &Line, text: impl Into<SharedString>, cx: &App) -> Div {
        line.render(text.into()).mb(self.drop(cx) - line.drop(cx))
    }

    /// The bottom margin that stands an icon or a button `inset` above its own lower edge on
    /// this line's baseline.
    pub fn stand(&self, inset: Pixels, cx: &App) -> Pixels {
        self.drop(cx) - inset
    }
}

/// The line a page or section title is set in.
pub fn title_line(cx: &App) -> Line {
    Line {
        family: crate::fonts::heading(cx),
        weight: FontWeight::SEMIBOLD,
        size: 1.25,
    }
}

/// A title that folds what is under it, with a muted count beside it. The chevron, the title and
/// the count stand on one baseline.
pub struct FoldTitle {
    pub title: SharedString,
    pub count: SharedString,
    pub line: Line,
    pub open: bool,
}

impl FoldTitle {
    pub fn render(self, cx: &App) -> Div {
        let count = Line {
            family: cx.theme().font_family.clone(),
            weight: FontWeight::NORMAL,
            size: 0.875,
        };
        let icon = if self.open { IconName::ChevronDown } else { IconName::ChevronRight };
        // The small icon is 0.875rem and its chevron is drawn a third of that above its edge.
        let inset = cx.theme().font_size * (0.875 / 3.);
        h_flex()
            .items_end()
            .gap_2()
            .child(div().flex_none().mb(self.line.stand(inset, cx)).child(Icon::new(icon).small()))
            .child(self.line.render(self.title))
            .child(self.line.beside(&count, self.count, cx).text_color(cx.theme().muted_foreground))
    }
}

pub fn heading(title: SharedString, subtitle: SharedString, actions: Vec<AnyElement>, cx: &App) -> Div {
    h_flex()
        .gap_3()
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .gap_1()
                .child(self::title(title, cx).truncate())
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(subtitle)),
        )
        .children(actions)
}
