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
mod usage;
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
    ActiveTheme, Disableable, Icon, Sizable, WindowExt,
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
    settings: Entity<crate::settings_page::Settings>,
    updates: Entity<crate::updates::Updates>,
    paths: ApplicationPaths,
    session: Entity<Session>,
    cycles: Entity<Projection<Vec<CycleSummary>>>,
    /// The branding pack's product name and logos, shown at the head of the sidebar.
    brand: Entity<Projection<sidebar::Brand>>,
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
    runs: usage::Runs,
    /// Whether the usage question was put in this session, so it never comes back after a No.
    asked: bool,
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
        // A focused button that goes away, such as Seal Cycle once it is done, would take the shortcuts with it.
        cx.on_focus_lost(window, |this, window, cx| {
            if !window.has_active_dialog(cx) {
                window.focus(&this.focus, cx);
            }
        })
        .detach();
        let tests = Projection::load(&session, &[Change::Library], palette::tests, cx);
        let brand = Projection::load(&session, &[Change::Settings], sidebar::brand, cx);
        cx.observe(&brand, |_, _, cx| cx.notify()).detach();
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
                let message = crate::client::reason(error).to_owned();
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
                this.count_runs(cx);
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
            this.ask_usage(window, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&session, window, |this, _, change: &Change, w, cx| {
            if *change == Change::Connection {
                this.active_cycle = None;
                this.close_palette(w, cx);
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
        cx.observe_keystrokes(|this, _, _, cx| this.settings.read(cx).statistics.input()).detach();
        let console = cx.new(|cx| Console::new(session.clone(), window, cx));
        cx.observe(&console, |_, console, cx| {
            if !console.read(cx).visible {
                cx.notify();
            }
        })
        .detach();
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        let problems = std::mem::take(&mut cx.default_global::<crate::keymap::Problems>().0);
        if !problems.is_empty() {
            // The window shows notices only once it has opened.
            cx.defer_in(window, move |this, window, cx| {
                let notice = Notice {
                    title: "Keybindings Need Attention".into(),
                    message: problems.join("\n"),
                    details: None,
                    tone: Tone::Warning,
                };
                this.notify(notice, window, cx);
            });
        }
        let connection = cx.new(|cx| Connection::new(session.clone(), paths.clone(), cx));
        let history = History::default();
        let (page, header) = page::open(history.current.clone(), session.clone(), window, cx);
        let tree = sidebar::Tree::new(&session, cx);
        Self {
            palette: None,
            tests,
            brand,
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
            runs: Default::default(),
            asked: false,
            stopping: false,
            deadline: None,
        }
    }

    fn notify(&self, notice: Notice, window: &mut Window, cx: &mut App) {
        let inbox = self.session.read(cx).inbox.clone();
        inbox.update(cx, |inbox, cx| inbox.push(notice, window, cx));
    }

    fn visit(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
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
        // An installed organization pack names the app through its title template.
        let app = crate::organization::installed_appearance()
            .map(|a| a.title_template.replace("{app}", &a.label))
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "Dokime".into());
        if self.session.read(cx).client.is_none() && !matches!(self.history.current, Route::Settings(_) | Route::Plugin { .. }) {
            window.set_window_title(&format!("Connection — {app}"));
            return;
        }
        let running = if self.running(cx) > 0 { "Running · " } else { "" };
        window.set_window_title(&format!("{running}{} — {app}", self.header.title));
    }

    /// The breadcrumb beside the arrows: the section, then the open item, each earlier step a link.
    fn trail(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.foreground);
        let current = &self.history.current;
        let name = match current {
            Route::Library | Route::Test(_) => "Library",
            Route::Cycles | Route::Cycle { .. } => "Cycles",
            Route::Comparison { .. } => "Comparison",
            Route::Notifications => "Notifications",
            Route::Settings(_) | Route::Plugin { .. } => "Settings",
        };
        let mut steps: Vec<(SharedString, Option<Route>)> = vec![(name.into(), None)];
        if let Route::Cycle { cycle, case, execution, .. } = current {
            steps[0].1 = Some(Route::Cycles);
            let item = (case.is_some() || execution.is_some()).then(|| Route::Cycle {
                cycle: cycle.clone(),
                case: None,
                execution: None,
                focus: false,
            });
            steps.push((self.header.title.clone(), item));
        }
        let last = steps.len() - 1;
        let crumbs = steps.into_iter().enumerate().flat_map(|(position, (title, route))| {
            let separator = (position > 0).then(|| div().flex_shrink_0().child("/").into_any_element());
            let step = div().id(("trail", position)).min_w_0().truncate().child(title);
            let step = match route.filter(|_| position < last) {
                Some(route) => step
                    .cursor_pointer()
                    .hover(move |s| s.text_color(hover))
                    .on_click(cx.listener(move |this, _, window, cx| this.visit(route.clone(), window, cx)))
                    .into_any_element(),
                None => step.into_any_element(),
            };
            separator.into_iter().chain(std::iter::once(step))
        });
        h_flex()
            .id("trail")
            .min_w_0()
            .pl_1()
            .gap_1p5()
            .overflow_hidden()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .text_color(muted)
            .children(crumbs.collect::<Vec<_>>())
            .into_any_element()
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

    /// The sidebar's one control: the toolbar button (and its shortcut) folds it to a rail of icons
    /// or opens it again, in every window size and in focus mode alike.
    pub(super) fn toggle_sidebar(&mut self, _: &mut Window, cx: &mut Context<Self>) {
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
        // The window's root holds focus between views; its id and role let assistive technology
        // announce the application rather than the bare window.
        let root = v_flex()
            .id("dokime-shell")
            .role(gpui_kit::Role::Application)
            .aria_label("Dokime")
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(Self::run_command))
            .child(self.settings.read(cx).statistics.pointer());
        if self.stopping {
            return root.child(v_flex().size_full().items_center().justify_center().child("Stopping Backend and Saving Evidence…"));
        }
        let narrow = w.viewport_size().width < px(1000.);
        let connected = self.session.read(cx).client.is_some();
        let height = control_height(cx);
        let trail = if connected { Some(self.trail(cx)) } else { None };
        let theme = cx.theme();
        // Like Kastalia and Zed: navigation at the left, one search field in the middle that names
        // its shortcut, window-wide views at the right.
        // Like Zed: the menus lead, then history; the sidebar carries its own toggle.
        let mut left = h_flex().flex_1().min_w_0().gap_1().child(div().min_w_0().max_w(rems(17.)).h(height).child(self.menu.clone()));
        if connected {
            // Like Kastalia: plain arrows, then the muted trail of where the page sits.
            for (name, icon, forward) in [("Back", "icons/arrow-left.svg", false), ("Forward", "icons/arrow-right.svg", true)] {
                left = left.child(
                    Button::new(name)
                        .ghost()
                        .small()
                        .size(height)
                        .icon(Icon::empty().path(icon))
                        .tooltip(shortcut_tooltip(name, if forward { "GoForward" } else { "GoBack" }, cx))
                        .disabled(!self.history.can_travel(forward))
                        .on_click(cx.listener(move |this, _, window, cx| this.travel(forward, window, cx))),
                );
            }
            left = left.children(trail);
        }
        let keys = shortcut_keys("Search", cx);
        let search = h_flex()
            .id("command-palette")
            .role(gpui_kit::Role::Button)
            .aria_label("Search")
            .flex_1()
            .min_w(rems(10.))
            .max_w(rems(28.))
            .h(height)
            .px_2()
            .gap_2()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.secondary)
            .text_sm()
            .text_color(theme.muted_foreground)
            .cursor_pointer()
            .hover(|s| s.bg(theme.muted))
            .child(Icon::new(IconName::Search).small())
            .child(div().flex_1().child("Search"))
            .when_some(keys, |s, keys| s.child(div().text_xs().font_family(theme.mono_font_family.clone()).child(keys)))
            .on_click(cx.listener(|this, _, w, cx| this.open_palette(false, w, cx)))
            .test_support();
        let mut right = h_flex().flex_1().min_w_0().gap_1().justify_end();
        // Focus mode is a view of the whole window, so it lives in the app bar.
        if connected && let Route::Cycle { focus, .. } = self.history.current {
            right = right.child(
                Button::new("focus-mode")
                    .ghost()
                    .small()
                    .size(height)
                    .icon(if focus { IconName::Minimize2 } else { IconName::Maximize2 })
                    .tooltip(shortcut_tooltip(if focus { "Exit Focus Mode" } else { "Focus Mode" }, "ToggleFocusMode", cx))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_focus(w, cx))),
            );
        }
        if connected && let Some(label) = self.updates.read(cx).badge {
            right = right.child(Button::new("update-badge").small().min_h(height).label(label).on_click(cx.listener(|this, _, w, cx| {
                if this.updates.read(cx).ready {
                    this.restart(w, cx);
                } else {
                    this.updates.update(cx, |u, cx| u.show(false, w, cx));
                }
            })));
        }
        let bar = h_flex().gap_2().px_2().py_1().border_b_1().border_color(theme.border).child(left).child(search).child(right);
        if !connected {
            return root
                .child(bar)
                .child(div().flex_1().min_h_0().child(self.connection.clone()))
                .when(self.console.read(cx).visible, |r| r.child(self.console.clone()))
                .child(self.status(w.viewport_size().width, cx))
                .children(self.palette(w, cx));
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
            .pl_6()
            .py_6()
            // The page's scrolling column carries the scrollbar gutter, so the page itself keeps
            // only a narrow right edge and the header lines up with the column's content.
            .pr(crate::components::PAGE_EDGE)
            .gap_6()
            .when(!matches!(self.history.current, Route::Cycle { .. }), |p| {
                p.child(div().pr(crate::components::SCROLL_GUTTER).child(header))
            })
            .child(crate::components::focus_room(v_flex().flex_1().min_h_0().overflow_hidden()).child(self.page.clone()));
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
        let body = if self.layout.collapsed || narrow {
            // The open sidebar fills what holds it, so it gets its own width and the page the rest.
            let held = div().h_full().flex_none().when(!self.layout.collapsed, |held| held.w(px(sidebar)));
            h_flex().items_stretch().size_full().child(held.child(self.sidebar(self.layout.collapsed, cx))).child(page).into_any_element()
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
        root.child(bar)
            .child(div().flex_1().min_h_0().child(body))
            // The status bar spans the whole window, under the sidebar too, in every mode.
            .child(self.status(w.viewport_size().width, cx))
            .children(self.palette(w, cx))
    }
}

/// `title`, with the first keys bound to the command `name` (as the keybindings files have them).
pub(super) fn shortcut_tooltip(title: &str, name: &str, cx: &App) -> String {
    match shortcut_keys(name, cx) {
        Some(keys) => format!("{title} ({keys})"),
        None => title.to_owned(),
    }
}

/// The first keys bound to the command `name`, spelled for people ("Ctrl+K").
fn shortcut_keys(name: &str, cx: &App) -> Option<String> {
    let keys = cx.try_global::<crate::keymap::Shortcuts>().and_then(|s| s.keys(name).next())?;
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
    Some(label)
}

#[cfg(test)]
mod tests;
