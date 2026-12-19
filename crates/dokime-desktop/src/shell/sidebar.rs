// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::Shell;
use crate::{
    connection::host,
    route::{Route, SECTIONS, Section},
};
use component::sidebar::{Sidebar, SidebarCollapsible, SidebarMenu, SidebarMenuItem};
use dokime_client_internal::{CycleSummary, CyclesListOptions, PageRequest};
use gpui_kit::assets::IconName;
use gpui_kit::*;

pub async fn cycles(host: host::Session) -> Result<Vec<CycleSummary>, tonic::Status> {
    let context = host.call_options().map_err(|e| tonic::Status::internal(e.to_string()))?;
    let mut options = CyclesListOptions {
        context,
        at: None,
        page: Some(PageRequest { page_size: 256, ..Default::default() }),
    };
    let mut rows = vec![];
    loop {
        let reply = host.client().cycles.list_with(Default::default(), Default::default(), Default::default(), options.clone()).await?;
        rows.extend(reply.cycles);
        if reply.next_page_token.is_empty() {
            break;
        }
        options.at = reply.resolved_at;
        let page = options.page.as_mut().expect("cycle page");
        if page.page_token == reply.next_page_token {
            return Err(tonic::Status::data_loss("Cycle page repeated"));
        }
        page.page_token = reply.next_page_token;
    }
    rows.sort_by_key(|cycle| std::cmp::Reverse(cycle.created_at.map(|time| (time.seconds, time.nanos))));
    Ok(rows)
}

pub fn label(cycle: &CycleSummary) -> String {
    cycle.metadata.as_ref().map(|m| m.label.clone()).filter(|label| !label.is_empty()).unwrap_or_else(|| "Untitled Cycle".into())
}

impl Shell {
    pub(super) fn sidebar(&self, cx: &Context<Self>) -> impl IntoElement {
        let current = &self.history.current;
        let mut items = vec![];
        let unread = self.session.read(cx).inbox.read(cx).unread();
        for (name, icon, route) in [
            ("Cycles", IconName::ListChecks, Route::Cycles),
            ("Library", IconName::Library, Route::Library),
            ("History", IconName::Clock, Route::History),
            ("Notifications", IconName::Bell, Route::Notifications),
            ("Settings", IconName::Settings, Route::Settings(Section::Backends)),
        ] {
            let active = match route {
                Route::Settings(_) => matches!(current, Route::Settings(_) | Route::Plugin { .. }),
                Route::History => matches!(current, Route::History | Route::Detail { .. } | Route::Comparison { .. }),
                _ => current == &route,
            };
            let title = if route == Route::Notifications && unread > 0 { format!("{name} ({unread})") } else { name.to_owned() };
            let parent = SidebarMenuItem::new(title)
                .id(name)
                .icon(icon)
                .active(active && (name != "Settings" || self.layout.collapsed))
                .on_click(cx.listener(move |this, _, window, cx| this.visit(route.clone(), window, cx)));
            if self.layout.collapsed {
                items.push(parent);
                continue;
            }
            let mut children = vec![];
            if name == "Cycles" {
                for cycle in self.cycles.read(cx).value.iter().flatten() {
                    let active = matches!(current,Route::Cycle{cycle:id,..} if id==&cycle.cycle_id);
                    if !active && (cycle.sealed || cycle.archived) {
                        continue;
                    }
                    let id = cycle.cycle_id.clone();
                    children.push(SidebarMenuItem::new(label(cycle)).id(SharedString::from(id.clone())).active(active).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.visit(
                                Route::Cycle {
                                    cycle: id.clone(),
                                    case: None,
                                    execution: None,
                                    focus: false,
                                },
                                window,
                                cx,
                            )
                        }),
                    ));
                }
            }
            if name == "Settings" && active {
                for (section, label) in SECTIONS {
                    children.push(
                        SidebarMenuItem::new(label)
                            .id(label)
                            .active(current == &Route::Settings(section))
                            .on_click(cx.listener(move |this, _, window, cx| this.visit(Route::Settings(section), window, cx))),
                    );
                }
            }
            items.push(parent.default_open(true).click_to_open(true).children(children));
        }
        Sidebar::new("sidebar")
            .w_full()
            .collapsible(SidebarCollapsible::Icon)
            .collapsed(self.layout.collapsed)
            .child(SidebarMenu::new().children(items))
    }
}
