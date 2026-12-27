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
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{assets::IconName, prelude::FluentBuilder, *};
pub(super) use tree::Tree;
use tree::slot;

/// The branding pack's product name and logos.
#[derive(Clone, Default)]
pub(crate) struct Brand {
    name: SharedString,
    light: Option<std::sync::Arc<Image>>,
    dark: Option<std::sync::Arc<Image>>,
}

pub(super) async fn brand(host: crate::connection::host::Session) -> Result<Brand, tonic::Status> {
    use dokime_client_internal::{BackendAppearanceOptions, LogoVariant};
    let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
    let reply = host.client().backend.appearance_with(BackendAppearanceOptions { context, ..Default::default() }).await?;
    let appearance = reply.appearance.unwrap_or_default();
    let logo = |variants: [LogoVariant; 2]| {
        variants.into_iter().find_map(|v| appearance.logos.iter().find(|l| l.variant() == v)).and_then(|l| decode(&l.data_uri))
    };
    Ok(Brand {
        name: if appearance.app_name.is_empty() { "Dokime".into() } else { appearance.app_name.clone().into() },
        light: logo([LogoVariant::TransparentOnLight, LogoVariant::ContainedOnLight]),
        dark: logo([LogoVariant::TransparentOnDark, LogoVariant::ContainedOnDark]),
    })
}

/// A logo's `data:` URI as an image GPUI can draw.
fn decode(uri: &str) -> Option<std::sync::Arc<Image>> {
    use base64::Engine as _;
    let (head, data) = uri.strip_prefix("data:")?.split_once(',')?;
    let format = match head.split(';').next()? {
        "image/png" => ImageFormat::Png,
        "image/svg+xml" => ImageFormat::Svg,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        _ => return None,
    };
    let bytes =
        if head.ends_with(";base64") { base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()? } else { percent_decode(data) };
    Some(std::sync::Arc::new(Image::from_bytes(format, bytes)))
}

/// An SVG logo drawn at exactly the device pixels `height` covers, so its fine lines stay crisp.
enum Drawing {}

impl Asset for Drawing {
    type Source = (std::sync::Arc<Image>, DevicePixels);
    type Output = Result<std::sync::Arc<RenderImage>, ImageCacheError>;

    fn load((logo, height): Self::Source, cx: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        let renderer = cx.svg_renderer();
        async move { draw(&renderer, logo.bytes(), height) }
    }
}

fn draw(renderer: &SvgRenderer, svg: &[u8], height: DevicePixels) -> Result<std::sync::Arc<RenderImage>, ImageCacheError> {
    let svg = renderer.parse_svg(svg)?;
    // GPUI tells a drawing's shape only once drawn, so a small one of a fixed width measures it.
    let shape = renderer.render_parsed(&svg, SvgSize::Size(size(DevicePixels(256), height)))?.size(0);
    let width = (height.0 as f32 * shape.width.0 as f32 / shape.height.0 as f32).round().max(1.) as i32;
    Ok(renderer.render_parsed(&svg, SvgSize::ExactSize(size(DevicePixels(width), height)))?)
}

/// `logo` at `height`, as wide as its shape asks up to `width`.
fn mark(logo: std::sync::Arc<Image>, height: Pixels, width: Pixels) -> Img {
    let source = match logo.format() {
        ImageFormat::Svg => ImageSource::from(move |window: &mut Window, cx: &mut App| {
            let height = DevicePixels((f32::from(height) * window.scale_factor()).round().max(1.) as i32);
            window.use_asset::<Drawing>(&(logo.clone(), height), cx)
        }),
        _ => logo.into(),
    };
    img(source).h(height).max_w(width).flex_none().object_fit(ObjectFit::Contain)
}

fn percent_decode(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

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
        // The branding pack's logo and name head the sidebar, with its one toggle beside them.
        let brand = self.brand.read(cx).value.clone().unwrap_or_default();
        let logo = if cx.theme().mode.is_dark() { brand.dark.or(brand.light) } else { brand.light.or(brand.dark) };
        let toggle = Button::new("toggle-sidebar")
            .ghost()
            .small()
            .size(row_height(cx))
            .icon(Icon::empty().path(if collapsed { "icons/panel-left-open.svg" } else { "icons/panel-left-close.svg" }))
            .tooltip(super::shortcut_tooltip(if collapsed { "Expand Sidebar" } else { "Collapse Sidebar" }, "ToggleSidebar", cx))
            .on_click(cx.listener(|this, _, w, cx| this.toggle_sidebar(w, cx)));
        let head = if collapsed {
            let side = row_height(cx);
            v_flex().items_center().gap_1().children(logo.map(|logo| mark(logo, side, side))).child(toggle)
        } else {
            // Equal sides centre the logo and name; a long name takes the empty side before it wraps.
            h_flex()
                .child(div().flex_1())
                .child(
                    h_flex().min_w_0().gap_2p5().children(logo.map(|logo| mark(logo, cx.theme().font_size * 2.25, px(96.)))).child(
                        div()
                            .min_w_0()
                            .line_clamp(2)
                            .text_ellipsis()
                            .text_lg()
                            .line_height(relative(1.2))
                            .font_family(crate::fonts::heading(cx))
                            .font_weight(FontWeight::BOLD)
                            .child(brand.name),
                    ),
                )
                .child(h_flex().flex_1().min_w(row_height(cx)).justify_end().child(toggle))
        };
        let head = head.id("sidebar-brand").flex_shrink_0().p_2().border_b_1().border_color(cx.theme().border).test_support();
        v_flex()
            .h_full()
            .flex_shrink_0()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .when(collapsed, |s| s.w(row_height(cx) + cx.theme().font_size + px(1.)))
            .when(!collapsed, |s| s.w_full())
            .child(head)
            .child(top)
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn logos_decode_from_data_uris() {
        let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E";
        assert_eq!(super::decode(svg).unwrap().bytes(), b"<svg xmlns='http://www.w3.org/2000/svg'/>");
        assert_eq!(super::decode("data:image/png;base64,iVBORw==").unwrap().bytes(), [0x89, b'P', b'N', b'G']);
        assert!(super::decode("data:text/plain,hello").is_none());
    }

    #[gpui_kit::test]
    fn a_wide_logo_keeps_its_shape(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::{DevicePixels, size};
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 160 40'/>";
        let drawn = super::draw(&cx.update(|cx| cx.svg_renderer()), svg, DevicePixels(68)).unwrap();
        assert_eq!(drawn.size(0), size(DevicePixels(272), DevicePixels(68)));
    }
}
