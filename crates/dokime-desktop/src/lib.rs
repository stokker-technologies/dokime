// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

pub mod client;
pub mod connection;
pub mod error;
pub mod native_session;
pub mod paths;
pub mod plots;
pub mod settings;
mod theme;

use gpui_kit::{AppContext, Context, IntoElement, Render, Styled, TitlebarOptions, Window, WindowOptions, component::Theme, div};

struct Shell;

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(Theme::global(cx).colors.background)
    }
}

pub fn run() {
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(|cx| {
        gpui_kit::init(cx);
        theme::install(cx);
        client::init(cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Dokime".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Shell)).detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
    });
}
