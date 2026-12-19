// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{
    artifacts, cycle, cycles, document, history, library, notifications,
    route::{Route, SECTIONS},
    settings_page,
    state::Session,
};
use gpui_kit::*;

#[derive(Clone)]
pub struct PageHeader {
    pub title: SharedString,
    pub subtitle: SharedString,
    pub actions: Vec<AnyView>,
}

impl EventEmitter<PageHeader> for Session {}

pub(super) fn open(route: Route, session: Entity<Session>, window: &mut Window, cx: &mut App) -> (AnyView, PageHeader) {
    let (title, subtitle) = match &route {
        Route::Cycles => ("Cycles", "Plan and monitor test cycles."),
        Route::Cycle { .. } => ("Cycle", "Cases and executions"),
        Route::Library => ("Library", "Test suites and cases"),
        Route::History => ("History", "Review completed executions."),
        Route::Detail { .. } => ("Execution", "Results and evidence"),
        Route::Comparison { .. } => ("Comparison", "Compare execution results."),
        Route::Settings(section) => ("Settings", SECTIONS.iter().find(|(id, _)| id == section).unwrap().1),
        Route::Plugin { .. } => ("Plugin", "Configuration and status"),
        Route::Artifacts { .. } => ("Artifacts", "Execution files"),
        Route::Document(_) => ("Document", "Execution evidence"),
        Route::Notifications => ("Notifications", "Recent messages and failures"),
    };
    let view = match route {
        Route::Library => cx.new(|cx| library::Library::new(session, route, window, cx)).into(),
        Route::Cycles => cx.new(|cx| cycles::Cycles::new(session, route, window, cx)).into(),
        Route::Cycle { .. } => cx.new(|cx| cycle::Cycle::new(session, route, window, cx)).into(),
        Route::History | Route::Detail { .. } | Route::Comparison { .. } => {
            cx.new(|cx| history::History::new(session, route, window, cx)).into()
        }
        Route::Settings(_) | Route::Plugin { .. } => cx.new(|cx| settings_page::Settings::new(session, route, window, cx)).into(),
        Route::Notifications => cx.new(|cx| notifications::Notifications::new(session, cx)).into(),
        Route::Artifacts { .. } => cx.new(|cx| artifacts::Artifacts::new(session, route, window, cx)).into(),
        Route::Document(source) => cx.new(|cx| document::Document::new(session, source, window, cx)).into(),
    };
    (
        view,
        PageHeader {
            title: title.into(),
            subtitle: subtitle.into(),
            actions: vec![],
        },
    )
}
