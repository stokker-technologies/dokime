// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::settings_page::file::{Density, Theme};
use gpui_kit::{Action, App, KeyBinding, Menu, MenuItem, component::GlobalState};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    Library,
    Test(String),
    #[default]
    Cycles,
    Cycle {
        cycle: String,
        case: Option<String>,
        execution: Option<String>,
        focus: bool,
    },
    History,
    Detail {
        execution: String,
    },
    Comparison {
        executions: Vec<String>,
    },
    Notifications,
    Settings(Section),
    Plugin {
        plugin: String,
    },
    Artifacts {
        execution: String,
    },
    Document(crate::document::Source),
}

impl Route {
    pub(crate) fn execution(detail: &dokime_client_internal::ExecutionDetail, execution: String) -> Self {
        Self::Cycle {
            cycle: detail.cycle_id.clone(),
            case: detail.summary.as_ref().map(|s| s.case_id.clone()),
            execution: Some(execution),
            focus: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Appearance,
    Reports,
    Updates,
    Backends,
    Remote,
    Storage,
    Sync,
    Telemetry,
    Plugins,
    Secrets,
    Diagnostics,
    About,
}

pub const SECTIONS: [(Section, &str); 12] = [
    (Section::Appearance, "Appearance"),
    (Section::Reports, "Reports"),
    (Section::Updates, "Updates"),
    (Section::Backends, "Backends"),
    (Section::Remote, "Remote Access"),
    (Section::Storage, "Storage"),
    (Section::Sync, "Sync"),
    (Section::Telemetry, "Telemetry"),
    (Section::Plugins, "Installed Plugins"),
    (Section::Secrets, "Secret Storage"),
    (Section::Diagnostics, "Diagnostics"),
    (Section::About, "About"),
];

#[derive(Default)]
pub struct History {
    pub current: Route,
    past: Vec<Route>,
    future: Vec<Route>,
}

impl History {
    pub fn visit(&mut self, next: Route) {
        if self.current != next {
            self.past.push(std::mem::replace(&mut self.current, next));
            self.future.clear();
        }
    }

    pub fn travel(&mut self, forward: bool) {
        let (from, to) = if forward { (&mut self.future, &mut self.past) } else { (&mut self.past, &mut self.future) };
        if let Some(next) = from.pop() {
            to.push(std::mem::replace(&mut self.current, next));
        }
    }

    pub fn can_travel(&self, forward: bool) -> bool {
        !(if forward { &self.future } else { &self.past }).is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Action)]
#[action(namespace = dokime, no_json)]
pub(crate) enum Command {
    Back,
    Forward,
    ToggleSidebar,
    ToggleConsole,
    ToggleFocus,
    OpenCycles,
    OpenLibrary,
    OpenNotifications,
    Settings(Option<Section>),
    CheckUpdates,
    Search,
    Shortcuts,
    Zoom(i16),
    SetTheme(Theme),
    SetDensity(Density),
    Quit,
}

pub(crate) const MENUS: [&str; 4] = ["File", "View", "Go", "Help"];

pub(crate) struct Entry {
    pub menu: &'static str,
    pub title: &'static str,
    pub icon: &'static str,
    pub keys: &'static [&'static str],
    pub command: Command,
}

pub(crate) fn commands() -> impl Iterator<Item = Entry> {
    use Command::*;
    type Spec = (&'static str, &'static str, &'static str, &'static [&'static str], Command);
    const ENTRIES: &[Spec] = &[
        ("File", "Settings", "settings", &["ctrl-,"], Settings(None)),
        ("File", "Quit", "log-out", &["ctrl-q"], Quit),
        ("View", "Command Palette", "search", &["ctrl-k", "ctrl-p"], Search),
        ("View", "Toggle Sidebar", "panel-left", &["ctrl-b"], ToggleSidebar),
        ("View", "Toggle Console", "terminal", &["ctrl-`"], ToggleConsole),
        ("View", "Focus Mode", "maximize", &["f11"], ToggleFocus),
        ("View", "Increase Text Size", "zoom-in", &["ctrl-+", "ctrl-="], Zoom(10)),
        ("View", "Decrease Text Size", "zoom-out", &["ctrl--"], Zoom(-10)),
        ("View", "Reset Text Size", "rotate-ccw", &["ctrl-0"], Zoom(0)),
        ("Go", "Back", "chevron-left", &["alt-left"], Back),
        ("Go", "Forward", "chevron-right", &["alt-right"], Forward),
        ("Go", "Cycles", "list-checks", &["ctrl-1"], OpenCycles),
        ("Go", "Library", "library", &["ctrl-2"], OpenLibrary),
        ("Go", "Notifications", "bell", &["ctrl-3"], OpenNotifications),
        ("Help", "Keyboard Shortcuts", "keyboard", &[], Shortcuts),
        ("Help", "Check for Updates…", "refresh-cw", &[], CheckUpdates),
        ("", "System Theme", "monitor", &[], SetTheme(Theme::System)),
        ("", "Light Theme", "sun", &[], SetTheme(Theme::Light)),
        ("", "Dark Theme", "moon", &[], SetTheme(Theme::Dark)),
        ("", "Compact Density", "list", &[], SetDensity(Density::Compact)),
        ("", "Comfortable Density", "layout-grid", &[], SetDensity(Density::Comfortable)),
        ("", "Touch Density", "hand", &[], SetDensity(Density::Touch)),
    ];
    ENTRIES.iter().map(|&(menu, title, icon, keys, command)| Entry { menu, title, icon, keys, command }).chain(SECTIONS.into_iter().map(
        |(section, title)| Entry {
            menu: "",
            title,
            icon: "settings",
            keys: &[],
            command: Settings(Some(section)),
        },
    ))
}

pub fn install(cx: &mut App) {
    cx.bind_keys(commands().flat_map(|entry| entry.keys.iter().map(move |key| KeyBinding::new(key, entry.command, None))));
    let menus: Vec<_> = MENUS
        .into_iter()
        .map(|name| {
            let mut items = vec![];
            for entry in commands().filter(|e| e.menu == name) {
                if matches!(entry.command, Command::Quit | Command::OpenCycles | Command::Zoom(10)) {
                    items.push(MenuItem::separator());
                }
                items.push(MenuItem::action(entry.title, entry.command));
            }
            Menu::new(name).items(items)
        })
        .collect();
    if cfg!(target_os = "macos") {
        cx.set_menus(menus);
    } else {
        GlobalState::global_mut(cx).set_app_menus(menus.into_iter().map(Menu::owned).collect());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn revisiting_keeps_forward_history_until_a_new_destination() {
        let mut history = History::default();
        history.visit(Route::Library);
        history.travel(false);
        history.visit(Route::Cycles);
        history.travel(true);
        assert_eq!(history.current, Route::Library);
        history.travel(false);
        history.visit(Route::Notifications);
        assert!(!history.can_travel(true));
    }
}
