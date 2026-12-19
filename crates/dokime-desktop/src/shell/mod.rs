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
mod sidebar;
#[cfg(test)]
#[path = "../cycle/workspace_tests.rs"]
mod workspace_tests;

pub(crate) use layout::Layout;
pub use page::PageHeader;

use crate::{
    app::connection::Connection,
    components::{heading, status_pill},
    notifications::{Notice, Tone},
    paths::ApplicationPaths,
    route::*,
    state::{Change, Projection, Session},
};
use component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    menu::AppMenuBar,
    resizable::{h_resizable, resizable_panel},
    sidebar::SidebarToggleButton,
    tag::TagVariant,
    v_flex,
};
use console::Console;
use dokime_client_internal::CycleSummary;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

pub struct Shell {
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
    console: Option<Entity<Console>>,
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
        let connection = cx.new(|cx| Connection::new(session.clone(), paths.clone(), cx));
        let history = History::default();
        let (page, header) = page::open(history.current.clone(), session.clone(), window, cx);
        let tree = sidebar::Tree::new(&session, cx);
        Self {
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
            console: None,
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

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.layout.collapsed = !self.layout.collapsed;
        self.settings.update(cx, |settings, cx| settings.sidebar(self.layout.sidebar, self.layout.collapsed, cx));
        cx.notify();
    }

    fn toggle_console(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.console.take().is_none() {
            self.console = Some(cx.new(|cx| Console::new(self.session.clone(), window, cx)));
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn toggle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut route = self.history.current.clone();
        if let Route::Cycle { focus, .. } = &mut route {
            *focus = !*focus;
            self.visit(route, window, cx);
        }
    }

    fn status(&self, cx: &Context<Self>) -> Div {
        let session = self.session.read(cx);
        let stale = session.stale || self.cycles.read(cx).error.is_some();
        let running = self.running(cx);
        let queued: u64 = self.cycles.read(cx).value.iter().flatten().map(|cycle| cycle.queued_count).sum();
        let (label, tone) = if self.stopping {
            ("Stopping", TagVariant::Warning)
        } else if session.stale {
            ("Reconnecting · Stale", TagVariant::Warning)
        } else if stale {
            ("Stale", TagVariant::Warning)
        } else {
            ("Connected", TagVariant::Success)
        };
        let sync = session.runtime.as_ref().and_then(|runtime| runtime.sync.as_ref());
        h_flex()
            .gap_3()
            .px_3()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_xs()
            .child(status_pill(label, tone))
            .children(session.status.connection.backend.as_ref().map(|backend| backend.display_name.clone()))
            .children(self.live_cycles(cx).next().map(|cycle| {
                let id = cycle.cycle_id.clone();
                let label = if running > 1 {
                    format!("{running} Running")
                } else if cycle.status() == dokime_client_internal::CycleStatus::Paused {
                    "Run Paused".into()
                } else {
                    "Run Active".into()
                };
                Button::new("run").small().label(label).on_click(cx.listener(move |this, _, window, cx| {
                    this.visit(
                        Route::Cycle {
                            cycle: id.clone(),
                            case: None,
                            execution: None,
                            focus: true,
                        },
                        window,
                        cx,
                    );
                }))
            }))
            .children((queued > 0).then(|| format!("{queued} Queued")))
            .children(sync.and_then(|sync| match sync.state() {
                dokime_client_internal::SyncState::Syncing => Some("Syncing"),
                dokime_client_internal::SyncState::Failed => Some("Sync Failed"),
                _ => None,
            }))
            .child(div().flex_1())
            .child(
                Button::new("console")
                    .small()
                    .ghost()
                    .icon(IconName::Terminal)
                    .label("Console")
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_console(window, cx))),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex()
            .track_focus(&self.focus)
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &OpenSettings, w, cx| this.settings.update(cx, |s, cx| s.open(None, w, cx))))
            .on_action(cx.listener(|this, _: &CheckUpdates, w, cx| this.updates.update(cx, |u, cx| u.show(true, w, cx))))
            .on_action(cx.listener(|this, _: &Quit, window, cx| this.request_close(window, cx)));
        if self.stopping {
            return root.child(v_flex().size_full().items_center().justify_center().child("Stopping Backend and Saving Evidence…"));
        }
        if self.session.read(cx).client.is_none() {
            return root.child(self.connection.clone());
        }
        let focused = matches!(self.history.current, Route::Cycle { focus: true, .. });
        let mut bar = h_flex()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                SidebarToggleButton::new().collapsed(self.layout.collapsed).on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            )
            .child(self.menu.clone());
        for (name, icon, forward) in [("Back", IconName::ChevronLeft, false), ("Forward", IconName::ChevronRight, true)] {
            bar = bar.child(
                Button::new(name)
                    .ghost()
                    .small()
                    .icon(icon)
                    .tooltip(name)
                    .disabled(!self.history.can_travel(forward))
                    .on_click(cx.listener(move |this, _, window, cx| this.travel(forward, window, cx))),
            );
        }
        if let Some(label) = self.updates.read(cx).badge {
            bar = bar.child(div().flex_1()).child(Button::new("update-badge").small().label(label).on_click(cx.listener(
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
            .child(self.page.clone());
        let body = if focused {
            page.into_any_element()
        } else if self.layout.collapsed {
            h_flex().items_stretch().size_full().child(self.sidebar(cx)).child(page).into_any_element()
        } else {
            let owner = cx.weak_entity();
            h_resizable("frame")
                .child(resizable_panel().size(px(self.layout.sidebar)).size_range(px(200.)..px(360.)).child(self.sidebar(cx)))
                .child(resizable_panel().child(page))
                .on_resize(move |state, _, cx| {
                    if let Some(size) = state.read(cx).sizes().first().copied() {
                        let _ = owner.update(cx, |this, cx| {
                            let width = f32::from(size).clamp(200., 360.);
                            if width != this.layout.sidebar {
                                this.layout.sidebar = width;
                                this.settings.update(cx, |settings, cx| settings.sidebar(width, this.layout.collapsed, cx));
                            }
                        });
                    }
                })
                .into_any_element()
        };
        root.on_action(cx.listener(|this, _: &Back, w, cx| this.travel(false, w, cx)))
            .on_action(cx.listener(|this, _: &Forward, w, cx| this.travel(true, w, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleConsole, w, cx| this.toggle_console(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleFocus, w, cx| this.toggle_focus(w, cx)))
            .on_action(cx.listener(|this, _: &OpenCycles, w, cx| this.visit(Route::Cycles, w, cx)))
            .on_action(cx.listener(|this, _: &OpenLibrary, w, cx| this.visit(Route::Library, w, cx)))
            .on_action(cx.listener(|this, _: &OpenHistory, w, cx| this.visit(Route::History, w, cx)))
            .on_action(cx.listener(|this, _: &OpenNotifications, w, cx| this.visit(Route::Notifications, w, cx)))
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
            .children(self.console.clone())
            .child(self.status(cx))
    }
}

#[cfg(test)]
mod tests;
