// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::{Projection, Shell, sidebar};
use crate::{
    components::dialog::Form,
    connection::host,
    keymap::Shortcuts,
    library::context,
    route::{Command, MENUS, Route, Section, commands},
    settings_page::row_height,
};
use component::scroll::ScrollableElement as _;
use dokime_client_internal as api;
use dokime_presentation::cycle;
use gpui_kit::base::actions::Cancel;
use gpui_kit::{
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        command::{Command as List, CommandGroup, CommandItem, CommandState},
        h_flex,
        kbd::Kbd,
        v_flex,
    },
    prelude::FluentBuilder,
    *,
};
use std::rc::Rc;

pub(super) struct Palette {
    /// Commands only (Ctrl+Shift+P), or commands with cycles, executions and tests (Search).
    commands_only: bool,
    state: Entity<CommandState>,
    previous: Option<FocusHandle>,
    executions: Entity<Projection<Vec<ResultRow>>>,
}

pub(super) struct ResultRow {
    title: String,
    detail: String,
    route: Route,
}

enum Pick {
    Command(Command),
    Visit(Route),
}

impl Shell {
    fn available(&self, command: Command, cx: &App) -> bool {
        use Command::*;
        let connected = self.session.read(cx).client.is_some();
        match command {
            Settings(Some(Section::Sharing | Section::Reports | Section::Sync | Section::Plugins | Section::Secrets)) => connected,
            ToggleFocus => connected && matches!(self.history.current, Route::Cycle { .. }),
            Back | Forward => connected && self.history.can_travel(command == Forward),
            ToggleSidebar | ToggleConsole | OpenCycles | OpenLibrary | OpenNotifications => connected,
            _ => true,
        }
    }

    pub(super) fn run_command(&mut self, command: &Command, w: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        if !self.available(*command, cx) || self.stopping {
            return;
        }
        self.close_palette(w, cx);
        match *command {
            Back | Forward => self.travel(*command == Forward, w, cx),
            ToggleSidebar => self.toggle_sidebar(w, cx),
            ToggleConsole => self.toggle_console(w, cx),
            ToggleFocus => self.toggle_focus(w, cx),
            OpenCycles => self.visit(Route::Cycles, w, cx),
            OpenLibrary => self.visit(Route::Library, w, cx),
            OpenNotifications => self.visit(Route::Notifications, w, cx),
            Settings(page) => self.settings.update(cx, |s, cx| s.open(page.map(Route::Settings), w, cx)),
            CheckUpdates => self.updates.update(cx, |u, cx| u.show(true, w, cx)),
            Quit => self.request_close(w, cx),
            Zoom(step) => self.settings.update(cx, |s, cx| s.zoom(step, cx)),
            SetTheme(theme) => self.settings.update(cx, |s, cx| s.save(|p| p.theme = theme, cx)),
            SetDensity(density) => self.settings.update(cx, |s, cx| s.save(|p| p.density = density, cx)),
            Shortcuts => shortcuts(w, cx),
            About => about(w, cx),
            Search => self.open_palette(false, w, cx),
            Palette => self.open_palette(true, w, cx),
        }
    }

    pub(super) fn open_palette(&mut self, commands_only: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.session.update(cx, |_, cx| cx.emit(crate::state::Change::Library));
        let previous = w.focused(cx);
        let state = cx.new(|cx| CommandState::new(w, cx));
        state.focus_handle(cx).focus(w, cx);
        let executions = Projection::load(&self.session, &[], executions, cx);
        cx.observe(&executions, |_, _, cx| cx.notify()).detach();
        self.palette = Some(Palette {
            commands_only,
            state,
            previous,
            executions,
        });
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.take() {
            w.focus(palette.previous.as_ref().unwrap_or(&self.focus), cx);
            cx.notify();
        }
    }

    pub(super) fn palette(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let query = palette.state.read(cx).query(cx).to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        // An exact title leads, then titles as the commands rank them, then matches in the detail.
        let rank = |title: &str, detail: &str| {
            let title = title.to_lowercase();
            if title == query.trim() {
                return Some(0);
            }
            score(&title, &words).map(|score| score + 1).or_else(|| {
                let detail = detail.to_lowercase();
                words.iter().all(|word| title.contains(word) || detail.contains(word)).then_some(4)
            })
        };
        let shortcuts = cx.try_global::<Shortcuts>();
        let bound = |name: &str| -> Vec<&'static str> { shortcuts.map(|s| s.keys(name).collect()).unwrap_or_default() };
        if palette.commands_only {
            // Kastalia's palette: every command with its menu and keys, the best matches first.
            let mut entries: Vec<_> = commands()
                .filter(|e| self.available(e.command, cx) && e.command != Command::Palette)
                .filter_map(|e| Some((score(&format!("{} {}", e.menu, e.title).to_lowercase(), &words)?, e)))
                .collect();
            entries.sort_by_key(|(score, _)| *score);
            let (items, picks): (Vec<_>, Vec<_>) =
                entries.into_iter().map(|(_, e)| (item(e.title.into(), e.menu.into(), e.icon, bound(e.name), true), e.command)).unzip();
            let owner = cx.weak_entity();
            let list = List::new(&palette.state)
                .filterable(false)
                .large()
                .placeholder("Type a Command")
                .aria_label("Command Palette")
                .max_h(px(420.).min(w.viewport_size().height - px(230.)))
                .group(CommandGroup::new().items(items))
                .on_query(cx.listener(|_, _, _, cx| cx.notify()))
                .on_confirm(move |index, w, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.close_palette(w, cx);
                        this.run_command(&picks[index.row], w, cx)
                    });
                })
                .empty(|_, _, cx| div().p_3().text_sm().text_color(cx.theme().muted_foreground).child("No Matching Commands"));
            return Some(self.overlay(list, w, cx).into_any_element());
        }
        let mut groups: [Vec<_>; 4] = Default::default();
        for entry in commands().filter(|e| self.available(e.command, cx) && e.command != Command::Search) {
            let page = matches!(entry.command, Command::Settings(Some(_)));
            let detail = if page { "Settings" } else { "" };
            if let Some(score) = rank(entry.title, detail) {
                groups[0].push((
                    score,
                    item(entry.title.into(), detail.into(), entry.icon, bound(entry.name), false),
                    Pick::Command(entry.command),
                ));
            }
        }
        let cycles = self.cycles.read(cx);
        let tests = self.tests.read(cx);
        let executions = palette.executions.read(cx);
        if self.session.read(cx).client.is_some() {
            for (title, route) in self.settings.read(cx).plugin_routes(cx) {
                if let Some(score) = rank(&title, "Settings") {
                    groups[0].push((score, item(title, "Settings".into(), "settings", vec![], false), Pick::Visit(route)));
                }
            }
            for c in cycles.value.iter().flatten().filter(|_| !words.is_empty()) {
                let title = sidebar::label(c);
                let status = if c.status() == api::CycleStatus::Paused { "Paused" } else { cycle::cycle_label(c, false) };
                if let Some(score) = rank(&title, status) {
                    let route = Route::Cycle {
                        cycle: c.cycle_id.clone(),
                        case: None,
                        execution: None,
                        focus: false,
                    };
                    groups[1].push((score, item(title, status.into(), "list-checks", vec![], false), Pick::Visit(route)));
                }
            }
            if !words.is_empty() {
                for result in executions.value.iter().chain(&tests.value).flatten() {
                    if let Some(score) = rank(&result.title, &result.detail) {
                        let (index, icon) = if matches!(result.route, Route::Test(_)) { (3, "library") } else { (2, "file-text") };
                        groups[index].push((
                            score,
                            item(result.title.clone(), result.detail.clone(), icon, vec![], false),
                            Pick::Visit(result.route.clone()),
                        ));
                    }
                }
            }
        }
        let mut list = List::new(&palette.state)
            .filterable(false)
            .large()
            .placeholder("Search Commands, Cycles, Executions and Tests")
            .aria_label("Command Palette")
            .max_h(px(420.).min(w.viewport_size().height - px(230.)));
        let mut picks = Vec::new();
        for (heading, mut rows) in ["Commands", "Cycles", "Executions", "Tests"].into_iter().zip(groups) {
            rows.sort_by_key(|(score, _, pick)| {
                if words.is_empty() {
                    match pick {
                        Pick::Command(Command::OpenCycles) => 0,
                        Pick::Command(Command::OpenLibrary) => 1,
                        Pick::Command(Command::OpenNotifications) => 2,
                        Pick::Command(Command::Settings(None)) => 3,
                        Pick::Command(Command::Quit) => 5,
                        _ => 4,
                    }
                } else {
                    *score
                }
            });
            let (items, actions): (Vec<_>, Vec<_>) =
                rows.into_iter().take(if heading == "Commands" { usize::MAX } else { 50 }).map(|(_, item, pick)| (item, pick)).unzip();
            list = list.group(CommandGroup::new().label(heading).items(items));
            picks.push(actions);
        }
        let owner = cx.weak_entity();
        let message = if cycles.error.is_some() {
            "Cycles Unavailable"
        } else if executions.error.is_some() {
            "Executions Unavailable"
        } else if tests.error.is_some() {
            "Tests Unavailable"
        } else if !words.is_empty() && (tests.loading() || executions.loading() || cycles.loading()) {
            "Loading Results…"
        } else {
            "↑↓ Move · Enter Open · Esc Close"
        };
        let list = list
            .on_query(cx.listener(|_, _, _, cx| cx.notify()))
            .on_confirm(move |index, w, cx| {
                let _ = owner.update(cx, |this, cx| {
                    this.close_palette(w, cx);
                    match &picks[index.section][index.row] {
                        Pick::Command(command) => this.run_command(command, w, cx),
                        Pick::Visit(route) => this.visit(route.clone(), w, cx),
                    }
                });
            })
            .empty(|_, _, cx| div().p_3().text_sm().text_color(cx.theme().muted_foreground).child("No Matches"))
            .footer(move |_, _, cx| {
                div()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .px_3()
                    .py_1p5()
                    .text_size(rems(11. / 15.))
                    .text_color(cx.theme().muted_foreground)
                    .child(message)
            });
        Some(self.overlay(list, w, cx).into_any_element())
    }

    /// The palette's box over a dimmed window; Escape or a click outside closes it.
    fn overlay(&self, list: List, w: &Window, cx: &Context<Self>) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(72.))
            .bg(cx.theme().foreground.opacity(0.18))
            .capture_action(cx.listener(|this, _: &component::input::Escape, w, cx| {
                cx.stop_propagation();
                this.close_palette(w, cx)
            }))
            .capture_action(cx.listener(|this, _: &Cancel, w, cx| {
                cx.stop_propagation();
                this.close_palette(w, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, w, cx| this.close_palette(w, cx)))
            .child(
                div()
                    .w((w.rem_size() * (620. / 15.)).min(w.viewport_size().width - px(48.)))
                    .rounded(cx.theme().radius)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(list),
            )
    }
}

fn keys(bindings: &[&'static str]) -> impl IntoElement + use<> {
    // A binding can be a sequence of keystrokes, such as "ctrl-k ctrl-s": each is drawn in turn.
    let parsed: Vec<_> = bindings.iter().flat_map(|keys| keys.split_whitespace()).filter_map(|key| Keystroke::parse(key).ok()).collect();
    h_flex().gap_1().children(parsed.into_iter().map(Kbd::new))
}

/// How well `title` holds every one of `words`, both in lower case: 0 when it has them one after the
/// other, 1 when each starts a word of it, 2 otherwise (Kastalia's ranking).
fn score(title: &str, words: &[&str]) -> Option<u8> {
    if !words.iter().all(|word| title.contains(word)) {
        return None;
    }
    let parts: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).filter(|part| !part.is_empty()).collect();
    let row = parts.windows(words.len().max(1)).any(|run| run.iter().zip(words).all(|(part, word)| part.starts_with(word)));
    let starts = words.iter().all(|word| parts.iter().any(|part| part.starts_with(word)));
    Some(u8::from(!row) + u8::from(!starts))
}

/// One palette row; `path` puts the detail (the command's menu) before the title, as Kastalia does.
fn item(title: String, detail: String, icon: &'static str, bindings: Vec<&'static str>, path: bool) -> CommandItem {
    CommandItem::new().label(title.clone()).child(move |_, cx| {
        let muted = cx.theme().muted_foreground;
        h_flex()
            .flex_1()
            .min_w_0()
            .min_h(row_height(cx) - cx.theme().font_size * 0.75)
            .gap_2()
            .child(Icon::empty().path(format!("icons/{icon}.svg")).small().text_color(muted))
            .when(path && !detail.is_empty(), |r| r.child(div().flex_none().text_xs().text_color(muted).child(detail.clone())))
            .child(div().flex_1().min_w_0().truncate().text_size(rems(14. / 15.)).child(title.clone()))
            .when(!path && !detail.is_empty(), |r| {
                r.child(div().max_w(rems(13.)).truncate().text_xs().text_color(muted).child(detail.clone()))
            })
            .child(keys(&bindings))
    })
}

/// Help > About: the app's name and version, with a button that copies the version for support.
fn about(w: &mut Window, cx: &mut App) {
    let version = env!("CARGO_PKG_VERSION");
    Form {
        title: "About".into(),
        width: 24.,
        body: Rc::new(move |_, cx| {
            v_flex()
                .gap_1()
                .items_center()
                .py_4()
                .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Dokime"))
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(format!("Version {version}")))
                .child(
                    component::button::Button::new("copy-version")
                        .small()
                        .mt_3()
                        .icon(gpui_kit::assets::IconName::Copy)
                        .label("Copy Version")
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(format!("Dokime {version}")))),
                )
                .into_any_element()
        }),
        ..Default::default()
    }
    .open(w, cx);
}

fn shortcuts(w: &mut Window, cx: &mut App) {
    w.open_dialog(cx, |dialog, w, cx| {
        let mut body = v_flex()
            .id("shortcuts")
            .h(px(440.).min(w.viewport_size().height - px(192.)))
            .overflow_y_scrollbar()
            .gap_3()
            .pr(crate::components::SCROLL_GUTTER);
        for menu in MENUS {
            let shortcuts = cx.try_global::<Shortcuts>();
            let bound = |name: &str| -> Vec<&'static str> { shortcuts.map(|s| s.keys(name).collect()).unwrap_or_default() };
            let mut entries: Vec<_> = commands().filter(|e| e.menu == menu && !bound(e.name).is_empty()).collect();
            if entries.is_empty() {
                continue;
            }
            entries.sort_by_key(|e| e.title);
            body = body.child(v_flex().gap_1().child(div().text_sm().text_color(cx.theme().muted_foreground).child(menu)).children(
                entries.into_iter().map(|e| {
                    h_flex()
                        .min_h(row_height(cx))
                        .px_2()
                        .rounded(cx.theme().radius)
                        .hover(|r| r.bg(cx.theme().muted))
                        .child(div().flex_1().text_size(rems(0.9)).child(e.title))
                        .child(keys(&bound(e.name)))
                }),
            ));
        }
        dialog
            .entrance(component::dialog::DialogEntrance::None)
            .title("Keyboard Shortcuts")
            .w((w.rem_size() * (620. / 15.)).min(w.viewport_size().width - px(48.)))
            .overlay_closable(true)
            .child(body)
    });
}

async fn executions(host: host::Session) -> Result<Vec<ResultRow>, tonic::Status> {
    let context = context(&host)?;
    let executions = host
        .client()
        .executions
        .list_with(
            "",
            api::ExecutionSelection {
                archive: Some(api::ArchiveScope::All as i32),
                ..Default::default()
            },
            Default::default(),
            api::ExecutionOrder {
                descending: true,
                key: api::ExecutionOrderKey::StartedAt as i32,
            },
            api::ExecutionsListOptions {
                at: None,
                page: Some(api::PageRequest { page_size: 256, ..Default::default() }),
                context,
            },
        )
        .await?;
    let mut rows = vec![];
    for e in executions.executions {
        let Some(summary) = &e.summary else { continue };
        let title = e.admitted_template.as_ref().map(|m| m.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Execution".into());
        rows.push(ResultRow {
            title,
            detail: cycle::execution_status(&e).label().into(),
            route: Route::execution(&e, summary.execution_id.clone()),
        });
    }
    Ok(rows)
}

pub(super) async fn tests(host: host::Session) -> Result<Vec<ResultRow>, tonic::Status> {
    let suites = host.client().suites.list_with(api::SuitesListOptions { context: context(&host)?, at: None }).await?;
    let mut rows = vec![];
    for suite in suites.values {
        let detail = suite.metadata.map(|m| m.label).unwrap_or_default();
        for template in suite.templates {
            if let Some(title) = template.metadata.map(|m| m.label).filter(|s| !s.is_empty()) {
                rows.push(ResultRow {
                    route: Route::Test(title.clone()),
                    title,
                    detail: detail.clone(),
                });
            }
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::score;

    #[test]
    fn words_in_a_row_lead_then_word_starts() {
        assert_eq!(score("view toggle sidebar", &["toggle", "side"]), Some(0));
        assert_eq!(score("view toggle sidebar", &["side", "toggle"]), Some(1));
        assert_eq!(score("view toggle sidebar", &["bar"]), Some(2));
        assert_eq!(score("view toggle sidebar", &["toggle", "console"]), None);
        assert_eq!(score("view toggle sidebar", &[]), Some(0));
    }
}
