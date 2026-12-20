// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod closing;
mod console;
mod layout;
mod page;
#[path = "../palette/mod.rs"]
mod palette;
mod sidebar;
mod status;
#[cfg(test)]
#[path = "../cycle/workspace_tests.rs"]
mod workspace_tests;

pub(crate) use layout::Layout;
pub use page::PageHeader;

use crate::{
    app::connection::Connection,
    components::heading,
    notifications::{Notice, Tone},
    paths::ApplicationPaths,
    route::*,
    settings_page::control_height,
    state::{Change, Projection, Session},
};
use component::{
    ActiveTheme, Disableable, Icon, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::AppMenuBar,
    resizable::{h_resizable, resizable_panel, v_resizable},
    v_flex,
};
use console::Console;
use dokime_client_internal::CycleSummary;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub struct Shell {
    palette: Option<palette::Palette>,
    tests: Entity<Projection<Vec<palette::ResultRow>>>,
    drawer: bool,
    settings: Entity<crate::settings_page::Settings>,
    updates: Entity<crate::updates::Updates>,
    paths: ApplicationPaths,
    session: Entity<Session>,
    cycles: Entity<Projection<Vec<CycleSummary>>>,
    tree: sidebar::Tree,
    connection: Entity<Connection>,
    history: History,
    page: AnyView,
    header: PageHeader,
    menu: Entity<AppMenuBar>,
    console: Entity<Console>,
    active_cycle: Option<String>,
    layout: Layout,
    focus: FocusHandle,
    stopping: bool,
    deadline: Option<Task<()>>,
}

impl Shell {
    pub(crate) fn new(
        session: Entity<Session>, transport: crate::connection::ConnectionSession, paths: ApplicationPaths, layout: Layout,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_bounds(window, |this, w, cx| {
            if w.viewport_size().width >= px(1000.) {
                this.close_drawer(w, cx);
            }
        })
        .detach();
        let tests = Projection::load(&session, &[Change::Library], palette::tests, cx);
        cx.observe(&tests, |this, _, cx| {
            if this.palette.is_some() {
                cx.notify();
            }
        })
        .detach();
        let cycles = Projection::load(&session, &[Change::Runtime], sidebar::cycles, cx);
        cx.observe_in(&cycles, window, |this, cycles, window, cx| {
            if !cycles.read(cx).loading()
                && let Some(error) = &cycles.read(cx).error
            {
                let message = error.message().to_owned();
                this.notify(
                    Notice {
                        title: "Cycles Unavailable".into(),
                        message,
                        details: None,
                        tone: Tone::Error,
                    },
                    window,
                    cx,
                );
            }
            if !cycles.read(cx).loading() {
                this.watch_runs(cx);
            }
            if this.updates.read(cx).waiting
                && this.running(cx) == 0
                && !cycles.read(cx).loading()
                && cycles.read(cx).error.is_none()
                && !this.session.read(cx).stale
            {
                this.restart(window, cx);
            }
            this.title(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe(&session.read(cx).inbox.clone(), |_, _, cx| cx.notify()).detach();
        cx.observe_in(&session, window, |this, _, window, cx| {
            this.title(window, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&session, window, |this, _, change: &Change, w, cx| {
            if *change == Change::Connection {
                this.active_cycle = None;
                this.close_palette(w, cx);
                this.close_drawer(w, cx);
            }
        })
        .detach();
        cx.subscribe_in(&session, window, |this, _, route: &Route, window, cx| this.visit(route.clone(), window, cx)).detach();
        cx.subscribe_in(&session, window, |this, _, notice: &Notice, window, cx| this.notify(notice.clone(), window, cx)).detach();
        cx.subscribe_in(&session, window, |this, _, header: &PageHeader, window, cx| {
            this.header = header.clone();
            this.title(window, cx);
            cx.notify();
        })
        .detach();
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = owner.update(cx, |this, cx| this.request_close(window, cx));
            false
        });
        let updates = cx.new(|cx| {
            crate::updates::Updates::new(paths.clone(), &crate::settings_page::file::load(&paths.root).unwrap_or_default().updates, cx)
        });
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&updates, window, |this, _, _: &crate::updates::Restart, w, cx| this.restart(w, cx)).detach();
        let settings =
            cx.new(|cx| crate::settings_page::Settings::new(session.clone(), paths.clone(), transport, updates.clone(), window, cx));
        cx.subscribe(&settings, |this, _, layout: &Layout, cx| {
            this.layout = layout.clone();
            cx.notify();
        })
        .detach();
        let console = cx.new(|cx| Console::new(session.clone(), window, cx));
        cx.observe(&console, |_, console, cx| {
            if !console.read(cx).visible {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let connection = cx.new(|cx| Connection::new(session.clone(), paths.clone(), cx));
        let history = History::default();
        let (page, header) = page::open(history.current.clone(), session.clone(), window, cx);
        let tree = sidebar::Tree::new(&session, cx);
        Self {
            drawer: false,
            palette: None,
            tests,
            settings,
            updates,
            tree,
            paths,
            session,
            cycles,
            connection,
            history,
            page,
            header,
            menu: AppMenuBar::new(cx),
            console,
            active_cycle: None,
            layout,
            focus,
            stopping: false,
            deadline: None,
        }
    }

    fn notify(&self, notice: Notice, window: &mut Window, cx: &mut App) {
        let inbox = self.session.read(cx).inbox.clone();
        inbox.update(cx, |inbox, cx| inbox.push(notice, window, cx));
    }

    fn visit(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        self.close_drawer(window, cx);
        if matches!(route, Route::Settings(_) | Route::Plugin { .. }) {
            self.settings.update(cx, |s, cx| s.open(Some(route), window, cx));
            return;
        }
        if self.history.current == route {
            return;
        }
        self.history.visit(route);
        self.open(window, cx);
    }

    fn restart(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let local = matches!(self.session.read(cx).status.ownership, crate::native_session::BackendOwnership::OwnedLocal);
        let cycles = self.cycles.read(cx);
        let waiting = local && (self.running(cx) > 0 || cycles.loading() || cycles.error.is_some() || self.session.read(cx).stale);
        self.updates.update(cx, |u, cx| {
            u.waiting = waiting;
            u.restart = !waiting;
            cx.notify();
        });
        if waiting {
            self.updates.update(cx, |u, cx| u.show(false, w, cx));
        } else {
            self.request_close(w, cx);
        }
    }
    fn travel(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.history.can_travel(forward) {
            self.history.travel(forward);
            self.open(window, cx);
        }
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        (self.page, self.header) = page::open(self.history.current.clone(), self.session.clone(), window, cx);
        if let Route::Cycle { cycle, .. } = &self.history.current {
            self.active_cycle = Some(cycle.clone());
        }
        self.attach_cycle(cx);
        self.title(window, cx);
        cx.notify();
    }

    fn title(&self, window: &mut Window, cx: &App) {
        if self.session.read(cx).client.is_none() && !matches!(self.history.current, Route::Settings(_) | Route::Plugin { .. }) {
            window.set_window_title("Connection — Dokime");
            return;
        }
        let running = if self.running(cx) > 0 { "Running · " } else { "" };
        window.set_window_title(&format!("{running}{} — Dokime", self.header.title));
    }

    fn running(&self, cx: &App) -> u64 {
        self.live_cycles(cx).map(|cycle| cycle.running_count.max(1)).sum()
    }

    fn live_cycles<'a>(&'a self, cx: &'a App) -> impl Iterator<Item = &'a CycleSummary> {
        use dokime_client_internal::CycleStatus;
        self.cycles
            .read(cx)
            .value
            .iter()
            .flatten()
            .filter(|cycle| cycle.running_count > 0 || matches!(cycle.status(), CycleStatus::Running | CycleStatus::Paused))
    }

    fn close_drawer(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.drawer {
            self.drawer = false;
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn toggle_sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if w.viewport_size().width < px(1000.) || matches!(self.history.current, Route::Cycle { focus: true, .. }) {
            if self.drawer {
                self.close_drawer(w, cx);
            } else {
                self.drawer = true;
                w.focus(&self.focus, cx);
                cx.notify();
            }
            return;
        }
        self.layout.collapsed = !self.layout.collapsed;
        self.settings.update(cx, |settings, cx| settings.sidebar(self.layout.sidebar, self.layout.collapsed, cx));
        cx.notify();
    }

    fn toggle_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.console.update(cx, |console, cx| {
            console.visible = !console.visible;
            console.unseen = 0;
            if !console.visible {
                window.focus(&self.focus, cx);
            }
        });
        cx.notify();
    }

    fn toggle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut route = self.history.current.clone();
        if let Route::Cycle { focus, case, execution, .. } = &mut route {
            *focus = !*focus;
            // Keep the row picked since the route was opened, not the one the route started on.
            if let Ok(page) = self.page.clone().downcast::<crate::cycle::Cycle>()
                && let Some(selected) = page.read(cx).selected.clone()
            {
                (*case, *execution) = (None, Some(selected));
            }
            self.visit(route, window, cx);
        }
    }
}

impl Render for Shell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex()
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::run_command));
        if self.stopping {
            return root.child(v_flex().size_full().items_center().justify_center().child("Stopping Backend and Saving Evidence…"));
        }
        let focused = matches!(self.history.current, Route::Cycle { focus: true, .. });
        let narrow = w.viewport_size().width < px(1000.) || focused;
        let connected = self.session.read(cx).client.is_some();
        let height = control_height(cx);
        let mut bar = h_flex()
            .flex_wrap()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .when(connected, |bar| {
                bar.child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .small()
                        .size(height)
                        .icon(Icon::empty().path("icons/panel-left.svg"))
                        .tooltip("Toggle Sidebar")
                        .on_click(cx.listener(|this, _, w, cx| this.toggle_sidebar(w, cx))),
                )
            })
            .child(div().flex_1().min_w_0().max_w(rems(17.)).h(height).child(self.menu.clone()))
            .child(
                Button::new("command-palette")
                    .ghost()
                    .small()
                    .size(height)
                    .icon(IconName::Search)
                    .tooltip("Command Palette")
                    .on_click(cx.listener(|this, _, w, cx| this.open_palette(false, w, cx))),
            );
        if !connected {
            return root
                .child(bar)
                .child(div().flex_1().min_h_0().child(self.connection.clone()))
                .when(self.console.read(cx).visible, |r| r.child(self.console.clone()))
                .child(self.status(w.viewport_size().width, cx))
                .children(self.palette(w, cx));
        }
        for (name, icon, forward) in [("Back", IconName::ChevronLeft, false), ("Forward", IconName::ChevronRight, true)] {
            bar = bar.child(
                Button::new(name)
                    .ghost()
                    .small()
                    .size(height)
                    .icon(icon)
                    .tooltip(name)
                    .disabled(!self.history.can_travel(forward))
                    .on_click(cx.listener(move |this, _, window, cx| this.travel(forward, window, cx))),
            );
        }
        // Focus mode is a view of the whole window, so it lives in the app bar beside navigation.
        if let Route::Cycle { focus, .. } = self.history.current {
            bar = bar.child(
                Button::new("focus-mode")
                    .ghost()
                    .small()
                    .size(height)
                    .icon(if focus { IconName::Minimize2 } else { IconName::Maximize2 })
                    .tooltip(shortcut_tooltip(if focus { "Exit Focus Mode" } else { "Focus Mode" }, "ToggleFocusMode", cx))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_focus(w, cx))),
            );
        }
        if let Some(label) = self.updates.read(cx).badge {
            bar = bar.child(div().flex_1()).child(Button::new("update-badge").small().min_h(height).label(label).on_click(cx.listener(
                |this, _, w, cx| {
                    if this.updates.read(cx).ready {
                        this.restart(w, cx);
                    } else {
                        this.updates.update(cx, |u, cx| u.show(false, w, cx));
                    }
                },
            )));
        }
        let header = heading(
            self.header.title.clone(),
            self.header.subtitle.clone(),
            self.header.actions.iter().cloned().map(IntoElement::into_any_element).collect(),
            cx,
        );
        let page = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .p_6()
            .gap_6()
            .when(!matches!(self.history.current, Route::Cycle { .. }), |p| p.child(header))
            .child(v_flex().flex_1().min_h_0().overflow_hidden().child(self.page.clone()));
        use crate::settings_page::file::Density;
        let touch = matches!(cx.try_global::<Density>(), Some(Density::Touch));
        let sidebar = if touch && self.layout.sidebar == Layout::default().sidebar { 280. } else { self.layout.sidebar };
        let page = v_flex().flex_1().min_w_0().h_full().map(|p| {
            if self.console.read(cx).visible {
                // The console's height is dragged from its top edge, like the sidebar's width.
                p.child(
                    div().flex_1().min_h_0().child(
                        v_resizable("console-split")
                            .child(resizable_panel().child(page.size_full().min_h_0()))
                            .child(resizable_panel().size(px(260.)).size_range(px(120.)..px(900.)).child(self.console.clone())),
                    ),
                )
            } else {
                p.child(page.min_h_0())
            }
        });
        let body = if narrow {
            page.into_any_element()
        } else if self.layout.collapsed {
            h_flex().items_stretch().size_full().child(self.sidebar(self.layout.collapsed, cx)).child(page).into_any_element()
        } else {
            let owner = cx.weak_entity();
            h_resizable(if touch { "touch-frame" } else { "frame" })
                .child(
                    resizable_panel()
                        .size(px(sidebar))
                        .fixed()
                        .size_range(px(240.)..px(360.))
                        .child(self.sidebar(self.layout.collapsed, cx)),
                )
                .child(resizable_panel().child(page))
                .on_resize(move |state, _, cx| {
                    if let Some(size) = state.read(cx).sizes().first().copied() {
                        let _ = owner.update(cx, |this, cx| {
                            let width = f32::from(size).clamp(240., 360.);
                            if width != sidebar {
                                this.layout.sidebar = width;
                                this.settings.update(cx, |settings, cx| settings.sidebar(width, this.layout.collapsed, cx));
                            }
                        });
                    }
                })
                .into_any_element()
        };
        root.when(self.drawer && narrow, |root| {
            root.on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    this.close_drawer(w, cx)
                }
            }))
        })
        .child(bar)
        .child(div().flex_1().min_h_0().child(body))
        // The status bar spans the whole window, under the sidebar too.
        .child(self.status(w.viewport_size().width, cx))
        .when(self.drawer && narrow, |root| {
            root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(cx.theme().foreground.opacity(0.18))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| this.close_drawer(w, cx)))
                    .child(
                        div()
                            .h_full()
                            .w(px(sidebar).max(px(300.)))
                            .shadow_lg()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(self.sidebar(false, cx)),
                    ),
            )
        })
        .children(self.palette(w, cx))
    }
}

#[cfg(test)]
mod tests;

/// `title`, with the first keys bound to the command `name` (as the keybindings files have them).
fn shortcut_tooltip(title: &str, name: &str, cx: &App) -> String {
    let keys = cx.try_global::<crate::keymap::Shortcuts>().and_then(|s| s.keys(name).next());
    let Some(keys) = keys else { return title.to_owned() };
    let label = keys
        .split(' ')
        .map(|stroke| {
            stroke
                .split('-')
                .map(|part| {
                    let mut chars = part.chars();
                    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("{title} ({label})")
}
