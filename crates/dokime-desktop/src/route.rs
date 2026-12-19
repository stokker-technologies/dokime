// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use gpui_kit::{App, KeyBinding, Menu, MenuItem, component::GlobalState};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Route {
    Library,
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

gpui_kit::actions!(
    dokime,
    [
        Back,
        Forward,
        ToggleSidebar,
        ToggleConsole,
        ToggleFocus,
        OpenCycles,
        OpenLibrary,
        OpenHistory,
        OpenNotifications,
        OpenSettings,
        CheckUpdates,
        Quit
    ]
);

pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("alt-left", Back, None),
        KeyBinding::new("alt-right", Forward, None),
        KeyBinding::new("ctrl-b", ToggleSidebar, None),
        KeyBinding::new("ctrl-`", ToggleConsole, None),
        KeyBinding::new("f11", ToggleFocus, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-1", OpenCycles, None),
        KeyBinding::new("ctrl-2", OpenLibrary, None),
        KeyBinding::new("ctrl-3", OpenHistory, None),
        KeyBinding::new("ctrl-4", OpenNotifications, None),
        KeyBinding::new("ctrl-q", Quit, None),
    ]);
    let menus = vec![
        Menu::new("File").items([MenuItem::action("Settings", OpenSettings), MenuItem::separator(), MenuItem::action("Quit", Quit)]),
        Menu::new("View").items([
            MenuItem::action("Toggle Sidebar", ToggleSidebar),
            MenuItem::action("Toggle Console", ToggleConsole),
            MenuItem::action("Focus Mode", ToggleFocus),
        ]),
        Menu::new("Go").items([
            MenuItem::action("Back", Back),
            MenuItem::action("Forward", Forward),
            MenuItem::separator(),
            MenuItem::action("Cycles", OpenCycles),
            MenuItem::action("Library", OpenLibrary),
            MenuItem::action("History", OpenHistory),
            MenuItem::action("Notifications", OpenNotifications),
        ]),
        Menu::new("Help").items([MenuItem::action("Check for Updates…", CheckUpdates)]),
    ];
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
        history.visit(Route::History);
        assert!(!history.can_travel(true));
    }
}
