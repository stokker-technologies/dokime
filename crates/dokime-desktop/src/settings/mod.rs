// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

pub(crate) mod file;
mod firewall;
mod host;
mod install;
mod operations;
mod plugins;
mod remote;
mod rows;
mod secrets;
use operations::*;

use crate::{
    client,
    connection::{ConnectionSession, registry},
    paths::ApplicationPaths,
    route::{Route, SECTIONS, Section},
    state::{Change, Projection, Session},
    updates::Updates,
};
use file::{Density, Personal, Theme};
use gpui_kit::{
    component::{
        ActiveTheme, ThemeMode, WindowExt,
        group_box::GroupBoxVariant,
        input::{Input, InputEvent, InputState},
        setting::{SelectIndex, SettingItem, SettingSection, SettingsState},
        switch::Switch,
        v_flex,
    },
    *,
};
use rows::*;
use std::{rc::Rc, time::Duration};

pub(crate) struct Settings {
    session: Entity<Session>,
    paths: ApplicationPaths,
    transport: ConnectionSession,
    state: Entity<SettingsState>,
    personal: Personal,
    updates: Entity<Updates>,
    error: Option<String>,
    notice: Option<String>,
    profiles: Vec<registry::Profile>,
    plugins: Entity<Projection<Vec<plugins::Plugin>>>,
    sources: Entity<Projection<dokime_client_internal::SourcesGetResponse>>,
    secrets: Entity<Projection<secrets::Secrets>>,
    remote: Entity<Projection<remote::Remote>>,
    host: Entity<Projection<dokime_client_internal::host::SettingsGetResponse>>,
}

impl EventEmitter<crate::shell::Layout> for Settings {}
impl Settings {
    pub fn new(
        session: Entity<Session>, paths: ApplicationPaths, transport: ConnectionSession, updates: Entity<Updates>, window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let host = Projection::load(&session, &[Change::Settings], host::read, cx);
        cx.observe(&host, |_, _, cx| cx.notify()).detach();
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        let loaded = file::load(&paths.root);
        let error = loaded.as_ref().err().map(ToString::to_string);
        let personal = loaded.unwrap_or_default();
        let root = paths.root.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let path = root.clone();
                let next = cx.background_spawn(async move { file::load(&path) }).await;
                if this
                    .update(cx, |this, cx| {
                        let error = next.as_ref().err().map(ToString::to_string);
                        if this.error != error {
                            this.error = error;
                            cx.notify();
                        }
                        if let Ok(next) = next
                            && next != this.personal
                        {
                            this.apply(next, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let secrets = Projection::load(&session, &[Change::Settings], secrets::read, cx);
        let remote = Projection::load(&session, &[Change::Settings], remote::read, cx);
        cx.observe(&secrets, |_, _, cx| cx.notify()).detach();
        cx.observe(&remote, |_, _, cx| cx.notify()).detach();
        let plugins = Projection::load(&session, &[Change::Settings], plugins::read, cx);
        cx.observe(&plugins, |_, _, cx| cx.notify()).detach();
        let sources = Projection::load(&session, &[Change::Settings], host::sources, cx);
        cx.observe(&sources, |_, _, cx| cx.notify()).detach();
        let mut this = Self {
            sources,
            plugins,
            secrets,
            remote,
            session,
            paths,
            transport,
            state: cx.new(|cx| SettingsState::new(window, cx)),
            personal: Personal::default(),
            updates,
            error,
            notice: None,
            profiles: vec![],
            host,
        };
        this.apply(personal, cx);
        this
    }
    fn apply(&mut self, value: Personal, cx: &mut Context<Self>) {
        self.transport.set_preferences(dokime_client_internal::ClientPreferences {
            connect_timeout_ms: value.connect_timeout_ms,
            request_timeout_ms: value.request_timeout_ms,
        });
        if value.theme != self.personal.theme {
            match value.theme {
                Theme::System => component::Theme::sync_system_appearance(None, cx),
                Theme::Light => component::Theme::change(ThemeMode::Light, None, cx),
                Theme::Dark => component::Theme::change(ThemeMode::Dark, None, cx),
            }
            crate::theme::install(cx);
        }
        component::Theme::update(cx, |theme| theme.font_size = px(if value.density == Density::Compact { 13. } else { 15. }));
        if value.updates != self.personal.updates {
            self.updates.update(cx, |u, cx| u.configure(&value.updates, cx));
        }
        if value.window != self.personal.window {
            cx.emit(value.window.clone());
        }
        self.personal = value;
        cx.refresh_windows();
        cx.notify();
    }
    fn save(&mut self, change: impl FnOnce(&mut Personal), cx: &mut Context<Self>) {
        match file::save(&self.paths.root, change) {
            Ok(v) => {
                self.error = None;
                self.apply(v, cx);
            }
            Err(error) => {
                self.error = Some(error.to_string());
                cx.notify();
            }
        }
    }
    pub fn sidebar(&mut self, width: f32, collapsed: bool, cx: &mut Context<Self>) {
        self.save(
            |v| {
                v.window.sidebar = width;
                v.window.collapsed = collapsed;
            },
            cx,
        );
    }
    pub fn open(&mut self, route: Option<Route>, window: &mut Window, cx: &mut Context<Self>) {
        client::unary(cx, registry::load(), |this, result, cx| this.profiles(result, cx)).detach();
        self.present(route, window, cx);
    }
    fn present(&mut self, route: Option<Route>, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        let plugins = self.plugin_pages(cx).len();
        let plugin = match &route {
            Some(Route::Plugin { plugin }) => Some(self.plugin_index(plugin, cx)),
            _ => None,
        };
        self.state.update(cx, |state, cx| {
            state.set_query("", window, cx);
            if let Some(route) = route {
                let section = if let Route::Settings(section) = route { section } else { Section::Plugins };
                let page_ix = SECTIONS.iter().position(|(id, _)| *id == section).unwrap_or_default();
                let page_ix = plugin.unwrap_or(if page_ix > 8 { page_ix + plugins } else { page_ix });
                state.set_selected_index(SelectIndex { page_ix, group_ix: None }, cx);
            }
        });
        self.session.update(cx, |s, cx| s.invalidate(Change::Settings, cx));
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, w, _| {
            let size = w.viewport_size();
            dialog
                .title("Settings")
                .w(px(980.).min(size.width - px(48.)))
                .overlay(true)
                .keyboard(true)
                .child(div().h(px(670.).min(size.height - px(164.))).w_full().child(owner.clone()))
        });
    }
    fn profiles(&mut self, result: Result<registry::Document, crate::connection::ConnectionError>, cx: &mut Context<Self>) {
        match result {
            Ok(doc) => self.profiles = doc.profiles,
            Err(_) => self.notice = Some("Could not read or change saved backends.".into()),
        }
        cx.notify();
    }
    fn action(cx: &Context<Self>, run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> RowAction {
        let owner = cx.weak_entity();
        Rc::new(move |w, cx| {
            let _ = owner.update(cx, |this, cx| run(this, w, cx));
        })
    }
    fn number(
        title: &'static str, help: &'static str, value: u64, default: u64, change: impl Fn(&mut Self, u64, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> SettingItem {
        let change = Rc::new(change);
        let reset = (value != default).then(|| {
            let change = change.clone();
            Self::action(cx, move |this, _, cx| change(this, default, cx))
        });
        let edit = Self::action(cx, move |_, window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx));
            input.update(cx, |input, cx| input.set_value(value.to_string(), window, cx));
            let change = change.clone();
            let editor = input.clone();
            let dialog_id = window.open_dialog(cx, move |dialog, _, _| {
                dialog.title(title).child(Input::new(&editor).id("setting-number")).child("Enter a positive whole number and press Enter.")
            });
            cx.subscribe_in(&input, window, move |this, input, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Ok(n) = input.read(cx).value().parse::<u64>()
                    && n > 0
                {
                    w.close_dialog_by_id(dialog_id, cx);
                    change(this, n, cx);
                }
            })
            .detach();
        });
        row(title, help, reset, move || {
            let edit = edit.clone();
            component::button::Button::new(title).label(value.to_string()).on_click(move |_, w, cx| edit(w, cx))
        })
    }
    fn appearance(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        let owner = cx.entity();
        let theme = choice(
            "Theme",
            "Choose how Dokime looks.",
            self.personal.theme.clone() as usize,
            0,
            &["System", "Light", "Dark"],
            move |index| {
                let owner = owner.clone();
                Rc::new(move |_, cx| {
                    owner.update(cx, |this, cx| this.save(|p| p.theme = [Theme::System, Theme::Light, Theme::Dark][index].clone(), cx))
                })
            },
        );
        let owner = cx.entity();
        let density = choice(
            "Density",
            "Adjust the spacing and text size.",
            self.personal.density.clone() as usize,
            1,
            &["Compact", "Comfortable"],
            move |index| {
                let owner = owner.clone();
                Rc::new(move |_, cx| {
                    owner.update(cx, |this, cx| {
                        this.save(|p| p.density = if index == 0 { Density::Compact } else { Density::Comfortable }, cx)
                    })
                })
            },
        );
        let open = Self::action(cx, |this, _, cx| {
            let path = this.paths.root.join("settings.toml");
            if !path.exists() {
                this.save(|_| {}, cx);
            }
            if let Ok(url) = url::Url::from_file_path(path) {
                cx.open_url(url.as_str());
            }
        });
        vec![
            theme,
            density,
            row("Personal Settings", "Changes to settings.toml are applied automatically.", None, move || {
                button("Open Settings File", open.clone())
            }),
        ]
    }
    fn update_rows(&self, cx: &Context<Self>) -> Vec<SettingItem> {
        use component::Disableable;
        let policy = &self.updates.read(cx).policy;
        let checked = policy.automatic;
        let managed = policy.reason.is_some();
        let toggle = Self::action(cx, move |this, _, cx| this.save(|s| s.updates.automatic = !checked, cx));
        let check = Self::action(cx, |this, w, cx| this.updates.update(cx, |u, cx| u.show(true, w, cx)));
        vec![
            row(
                "Update Automatically",
                policy.reason.clone().unwrap_or_else(|| {
                    if cfg!(debug_assertions) {
                        "Development builds only check on request."
                    } else {
                        "Check hourly and stage signed updates."
                    }
                    .into()
                }),
                (!managed && !checked).then(|| toggle.clone()),
                move || {
                    let toggle = toggle.clone();
                    Switch::new("automatic").checked(checked).disabled(managed).on_click(move |_, w, cx| toggle(w, cx))
                },
            ),
            row("Running Version", env!("CARGO_PKG_VERSION"), None, move || button("Check Now", check.clone())),
            row("Release Source", policy.feed.clone(), None, div),
        ]
    }
}
impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = component::setting::Settings::new("settings")
            .state(&self.state)
            .sidebar_width(px(204.))
            .with_group_variant(GroupBoxVariant::Outline);
        for (heading, range) in [("General", 0..3), ("Connections", 3..5), ("Data", 5..8), ("Plugins", 8..10), ("System", 10..12)] {
            let mut group = SettingSection::new(heading);
            for &(section, title) in &SECTIONS[range] {
                let items = match section {
                    Section::Appearance => self.appearance(cx),
                    Section::Updates => self.update_rows(cx),
                    Section::Backends => self.backends(cx),
                    Section::Reports | Section::Telemetry | Section::Sync => self.preferences(section, cx),
                    Section::About => vec![row("Dokime", format!("Version {}", env!("CARGO_PKG_VERSION")), None, div)],
                    Section::Diagnostics => [
                        ("Application Root", self.paths.root.clone()),
                        ("Logs", self.paths.logs()),
                        ("Cache", self.paths.cache()),
                        ("Plugins", self.paths.plugins()),
                    ]
                    .into_iter()
                    .map(|(label, path)| row(label, path.display().to_string(), None, div))
                    .chain([self.support(cx)])
                    .collect(),
                    Section::Storage => self.storage(cx),
                    Section::Secrets => self.secrets(cx),
                    Section::Remote => self.remote(cx),
                    Section::Plugins => self.plugins(cx),
                };
                group = group.page(page(title, items));
                if section == Section::Plugins {
                    for plugin in self.plugin_pages(cx) {
                        group = group.page(page(plugin.title(), self.plugin(plugin, cx)));
                    }
                }
            }
            body = body.section(group);
        }
        v_flex()
            .size_full()
            .children(self.error.iter().chain(&self.notice).map(|error| {
                let message = div().text_color(cx.theme().danger).child(error.clone());
                #[cfg(test)]
                let message = {
                    use gpui_kit::test::TestSupportExt;
                    message.id("settings-error").test_support()
                };
                message
            }))
            .child(div().flex_1().min_h_0().child(body))
    }
}

#[cfg(test)]
mod tests;
