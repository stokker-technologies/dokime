// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

mod new_cycle;
mod review;
mod start;
use crate::{
    components::{FoldTitle, Line, pill},
    route::Route,
    state::{Change, Projection, Session},
};

use component::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::Scrollbar,
    tooltip::Tooltip,
    v_flex,
};
use dokime_client_internal::{SuitesListOptions, SuitesListResponse};
use dokime_sdk::{Metadata, Parameter};
use gpui_kit::*;
use gpui_kit::{assets::IconName, base::TestSupportExt, prelude::FluentBuilder};
pub(crate) use new_cycle::new_cycle;
use std::{collections::HashSet, rc::Rc};

pub(crate) fn context(host: &crate::connection::host::Session) -> Result<dokime_client_internal::CallOptions, tonic::Status> {
    host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))
}

#[derive(Default)]
struct Memory {
    collapsed: HashSet<String>,
    last: Option<String>,
    pending: Option<(String, String)>,
}
impl Global for Memory {}

pub(crate) fn add_cases(cycle: String, label: String, cx: &mut App) -> Route {
    cx.default_global::<Memory>().pending = Some((cycle, label));
    Route::Library
}

struct Template {
    suite_id: String,
    target: Option<String>,
    metadata: Metadata,
    parameters: Vec<Parameter>,
}
pub struct Library {
    session: Entity<Session>,
    suites: Entity<Projection<SuitesListResponse>>,
    search: Entity<InputState>,
    target: Option<(String, String)>,
    highlight: Option<String>,
    scroll: ScrollHandle,
    anchor: ScrollAnchor,
}
impl Library {
    pub fn new(session: Entity<Session>, route: Route, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let target = cx.default_global::<Memory>().pending.take();
        let suites = Projection::load(
            &session,
            &[Change::Library],
            |host| async move { host.client().suites.list_with(SuitesListOptions { context: context(&host)?, at: None }).await },
            cx,
        );
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Suites, Templates and Tags"));
        let scroll = ScrollHandle::new();
        let anchor = ScrollAnchor::for_handle(scroll.clone());
        let highlight = if let Route::Test(title) = route { Some(title) } else { None };
        let mut reveal = highlight.clone();
        cx.observe_in(&suites, window, move |this, data, w, cx| {
            if let Some(title) = &reveal
                && let Some(suite) = data
                    .read(cx)
                    .value
                    .iter()
                    .flat_map(|s| &s.values)
                    .find(|s| s.templates.iter().any(|t| t.metadata.as_ref().is_some_and(|m| &m.label == title)))
                && let Some(meta) = &suite.metadata
            {
                let id = meta.identifier.clone();
                cx.global_mut::<Memory>().collapsed.remove(&id);
                this.anchor.scroll_to(w, cx);
                reveal = None;
            }
            cx.notify()
        })
        .detach();
        cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        })
        .detach();
        Self {
            session,
            suites,
            search,
            target,
            highlight,
            scroll,
            anchor,
        }
    }

    fn sections(&self, cx: &Context<Self>) -> Result<Vec<Div>, String> {
        let data = self.suites.read(cx);
        let data = match (&data.value, &data.error) {
            (Some(value), _) => value,
            (None, Some(e)) => return Err(crate::client::reason(e).to_owned()),
            (None, None) => return Err("Loading Suites…".to_owned()),
        };
        let query = self.search.read(cx).value().trim().to_lowercase();
        let muted = cx.theme().muted_foreground;
        let touch = matches!(cx.try_global::<crate::settings_page::file::Density>(), Some(crate::settings_page::file::Density::Touch));
        let mut sections = vec![];
        for suite in &data.values {
            let Some(meta) = &suite.metadata else { continue };
            let id = meta.identifier.clone();
            let prefix = format!("{} {} {}", meta.label, id, suite.tags.join(" ")).to_lowercase();
            let matches = suite
                .templates
                .iter()
                .filter(|t| {
                    t.metadata.as_ref().is_some_and(|m| {
                        if query.is_empty() {
                            return true;
                        }
                        let text = format!("{} {} {}", m.label, m.description, t.tags.join(" ")).to_lowercase();
                        query.split_whitespace().all(|word| prefix.contains(word) || text.contains(word))
                    })
                })
                .collect::<Vec<_>>();
            if matches.is_empty() {
                continue;
            }
            let open = !query.is_empty() || !cx.global::<Memory>().collapsed.contains(&id);
            let count = matches.len();
            let line = crate::components::title_line(cx);
            let small = Line {
                family: cx.theme().mono_font_family.clone(),
                weight: FontWeight::NORMAL,
                size: 0.75,
            };
            let title = FoldTitle {
                title: meta.label.clone().into(),
                count: format!("{count} Template{}", if count == 1 { "" } else { "s" }).into(),
                line: line.clone(),
                open,
            };
            // Tags stand their text on the title's baseline too: it sits 5px above a tag's edge.
            let tags = line.stand(px(5.), cx);
            let header = h_flex()
                .id(format!("suite-{id}"))
                .items_end()
                .min_h(crate::settings_page::row_height(cx))
                .flex_wrap()
                .gap_2()
                .aria_label(meta.label.clone())
                .aria_expanded(open)
                .child(title.render(cx))
                .children(suite.tags.iter().cloned().map(|tag| div().mb(tags).child(pill(tag))))
                .when(suite.unavailable, |row| {
                    let warning = Line {
                        family: cx.theme().font_family.clone(),
                        size: 1.,
                        ..small.clone()
                    };
                    row.child(line.beside(&warning, "Suite Unavailable", cx).text_color(cx.theme().warning))
                })
                .when(query.is_empty(), |row| {
                    let id = id.clone();
                    row.cursor_pointer().on_click(cx.listener(move |_, _, _, cx| {
                        let collapsed = &mut cx.global_mut::<Memory>().collapsed;
                        if !collapsed.remove(&id) {
                            collapsed.insert(id.clone());
                        }
                        cx.notify()
                    }))
                })
                .test_support();
            // The identifier sits at the header row's right end, small and muted; the description stays under the title.
            let identifier = h_flex().ml_auto().gap_1().items_end().text_color(muted).child(line.beside(&small, id.clone(), cx)).child(
                Button::new(format!("copy-{id}"))
                    .mb(line.stand(px(5.), cx))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Copy)
                    .tooltip("Copy Suite Identifier")
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))),
            );
            let header = header.child(identifier);
            let details = (!meta.description.is_empty()).then(|| div().pl_6().text_sm().text_color(muted).child(meta.description.clone()));
            let mut section = v_flex().gap_2().flex_shrink_0().child(v_flex().child(header).children(details));
            if open {
                let mut table = crate::components::frame(cx).child(
                    crate::components::header_row(cx)
                        .child(div().w(relative(0.26)).child("Template"))
                        .child(div().flex_1().child("Description"))
                        .child(div().w(relative(0.24)).child("Tags"))
                        .child(div().w_8()),
                );
                for template in matches {
                    let info = template.metadata.as_ref().unwrap();
                    let description = info.description.clone();
                    let session = self.session.clone();
                    let item = Rc::new(Template {
                        suite_id: meta.identifier.clone(),
                        target: self.target.as_ref().map(|(id, _)| id.clone()),
                        metadata: info.clone(),
                        parameters: template.parameters.clone(),
                    });
                    let configure = move |window: &mut Window, cx: &mut App| start::open(session.clone(), item.clone(), window, cx);
                    let arrow = configure.clone();
                    let title = info.label.clone();
                    table = table.child(
                        crate::components::body_row(cx)
                            .id(format!("template-{}-{}", meta.identifier, info.identifier))
                            .aria_label(info.label.clone())
                            .when(self.highlight.as_ref() == Some(&info.label), |row| {
                                row.aria_selected(true).bg(cx.theme().accent).anchor_scroll(Some(self.anchor.clone()))
                            })
                            .py_1()
                            // Touch has no hover, so names and descriptions wrap instead of hiding in tooltips.
                            .when(touch, |row| row.whitespace_normal())
                            .when(!suite.unavailable, |row| {
                                row.cursor_pointer().hover(|s| s.bg(cx.theme().muted)).on_click(move |_, w, cx| configure(w, cx))
                            })
                            .child(
                                div()
                                    .id("template-name")
                                    .w(relative(0.26))
                                    .map(|d| if touch { d.line_clamp(2) } else { d.truncate() })
                                    .child(info.label.clone())
                                    .when(!touch, |d| d.tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx))),
                            )
                            .child(
                                div()
                                    .id("description")
                                    .flex_1()
                                    .min_w_0()
                                    .map(|d| if touch { d.line_clamp(3) } else { d.truncate() })
                                    .child(description.clone())
                                    .when(!touch, |d| d.tooltip(move |w, cx| Tooltip::new(description.clone()).build(w, cx))),
                            )
                            .child(h_flex().w(relative(0.24)).flex_wrap().gap_1().children(template.tags.iter().cloned().map(pill)))
                            .child(
                                div().w_8().child(
                                    Button::new("configure")
                                        .min_h(crate::settings_page::control_height(cx))
                                        .small()
                                        .ghost()
                                        .icon(IconName::ArrowRight)
                                        .disabled(suite.unavailable)
                                        .tooltip(if suite.unavailable { "Suite Unavailable" } else { "Configure and Add to Cycle" })
                                        .on_click(move |_, w, cx| {
                                            cx.stop_propagation();
                                            arrow(w, cx)
                                        }),
                                ),
                            )
                            .test_support(),
                    );
                }
                section = section.child(table);
            }
            sections.push(section);
        }
        if sections.is_empty() {
            return Err(if query.is_empty() { "No Suites" } else { "No Matching Templates" }.into());
        }
        Ok(sections)
    }
}
impl Render for Library {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A failed refresh keeps the suites already shown and says so above them.
        let failed = self.suites.read(cx).error.as_ref().map(|e| SharedString::from(crate::client::reason(e).to_owned()));
        let body = match self.sections(cx) {
            // The page scrolls by its own handle, which brings a highlighted template into view.
            Ok(sections) => div()
                .relative()
                .size_full()
                .child(
                    v_flex()
                        .id("suites")
                        .track_scroll(&self.scroll)
                        .overflow_y_scroll()
                        .gap_6()
                        .size_full()
                        .pr(crate::components::SCROLL_GUTTER)
                        .children(failed.map(|e| crate::components::notice(crate::components::Notice::Failed(e), cx)))
                        .children(sections)
                        .test_support(),
                )
                .child(Scrollbar::vertical(&self.scroll))
                .into_any_element(),
            Err(message) => div()
                .id("library-state")
                .aria_label(message.clone())
                .child(crate::components::notice_card(crate::components::Notice::Empty(message.into()), cx))
                .test_support()
                .into_any_element(),
        };
        let bar = h_flex()
            .gap_2()
            .child(div().flex_1().child(Input::new(&self.search).min_h(crate::settings_page::control_height(cx))))
            .when_some(self.target.as_ref(), |bar, (_, label)| {
                bar.child(div().max_w_64().truncate().child(format!("Adding to {label}"))).child(
                    Button::new("clear-cycle")
                        .min_h(crate::settings_page::control_height(cx))
                        .ghost()
                        .icon(IconName::X)
                        .tooltip("Clear Cycle")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.target = None;
                            cx.notify()
                        })),
                )
            });
        v_flex().size_full().gap_3().child(bar).child(div().flex_1().min_h_0().child(body))
    }
}
