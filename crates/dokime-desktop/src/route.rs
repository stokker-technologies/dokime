// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::settings_page::file::{Density, Theme};
use gpui_kit::{Action, App, Menu, MenuItem, component::GlobalState};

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
    Comparison {
        executions: Vec<String>,
    },
    Notifications,
    Settings(Section),
    Plugin {
        plugin: String,
    },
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
    Connection,
    Assistants,
    Updates,
    Privacy,
    Diagnostics,
    Identity,
    Reports,
    Sync,
    Storage,
    Sharing,
    Plugins,
    Secrets,
}

/// Settings pages: the Application group (this app on this machine) first, then the Server group
/// (the connected host). `settings::GROUPS` slices this list.
pub const SECTIONS: [(Section, &str); 13] = [
    (Section::Appearance, "Appearance"),
    (Section::Connection, "Connection"),
    (Section::Assistants, "Assistants"),
    (Section::Updates, "Updates"),
    (Section::Privacy, "Privacy"),
    (Section::Diagnostics, "Diagnostics"),
    (Section::Identity, "Identity"),
    (Section::Reports, "Reports"),
    (Section::Sync, "Sync"),
    (Section::Storage, "Storage"),
    (Section::Sharing, "Sharing"),
    (Section::Plugins, "Plugins"),
    (Section::Secrets, "Secrets"),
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
    Palette,
    Shortcuts,
    About,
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
    /// The command's name in keybinding files.
    pub name: &'static str,
    pub command: Command,
}

pub(crate) fn commands() -> impl Iterator<Item = Entry> {
    use Command::*;
    type Spec = (&'static str, &'static str, &'static str, &'static str, Command);
    const ENTRIES: &[Spec] = &[
        ("File", "Settings", "settings", "OpenSettings", Settings(None)),
        ("File", "Quit", "log-out", "Quit", Quit),
        ("View", "Command Palette", "square-terminal", "OpenCommandPalette", Palette),
        ("View", "Search", "search", "Search", Search),
        ("View", "Toggle Sidebar", "panel-left", "ToggleSidebar", ToggleSidebar),
        ("View", "Toggle Console", "terminal", "ToggleConsole", ToggleConsole),
        ("View", "Focus Mode", "maximize", "ToggleFocusMode", ToggleFocus),
        ("View", "Increase Text Size", "zoom-in", "IncreaseTextSize", Zoom(10)),
        ("View", "Decrease Text Size", "zoom-out", "DecreaseTextSize", Zoom(-10)),
        ("View", "Reset Text Size", "rotate-ccw", "ResetTextSize", Zoom(0)),
        ("Go", "Back", "chevron-left", "GoBack", Back),
        ("Go", "Forward", "chevron-right", "GoForward", Forward),
        ("Go", "Cycles", "list-checks", "GoCycles", OpenCycles),
        ("Go", "Library", "library", "GoLibrary", OpenLibrary),
        ("Go", "Notifications", "bell", "GoNotifications", OpenNotifications),
        ("Help", "Keyboard Shortcuts", "keyboard", "ShowShortcuts", Shortcuts),
        ("Help", "Check for Updates…", "refresh-cw", "CheckForUpdates", CheckUpdates),
        ("Help", "About Dokime", "info", "ShowAbout", About),
        ("", "System Theme", "monitor", "UseSystemTheme", SetTheme(Theme::System)),
        ("", "Light Theme", "sun", "UseLightTheme", SetTheme(Theme::Light)),
        ("", "Dark Theme", "moon", "UseDarkTheme", SetTheme(Theme::Dark)),
        ("", "Compact Density", "list", "UseCompactDensity", SetDensity(Density::Compact)),
        ("", "Comfortable Density", "layout-grid", "UseComfortableDensity", SetDensity(Density::Comfortable)),
        ("", "Touch Density", "hand", "UseTouchDensity", SetDensity(Density::Touch)),
    ];
    ENTRIES.iter().map(|&(menu, title, icon, name, command)| Entry { menu, title, icon, name, command }).chain(SECTIONS.into_iter().map(
        |(section, title)| Entry {
            menu: "Settings",
            title,
            icon: "settings",
            name: "",
            command: Settings(Some(section)),
        },
    ))
}

/// Binds the shipped keybindings, with the user's from `folder` laid over them.
pub fn install(folder: Option<&std::path::Path>, cx: &mut App) {
    crate::keymap::bind(folder, cx);
    crate::components::dialog::bind(cx);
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
