// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{components::empty_state, route::Route, state::Session};
use gpui_kit::*;

pub struct Cycle {
    pub session: Entity<Session>,
    pub route: Route,
}

impl Cycle {
    pub fn new(session: Entity<Session>, route: Route, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { session, route }
    }
}
impl Render for Cycle {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        empty_state("No Cases", "")
    }
}
