// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::{components::empty_state, state::Session};
use gpui_kit::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub execution: String,
}
pub struct Document {
    pub session: Entity<Session>,
    pub source: Source,
}

impl Document {
    pub fn new(session: Entity<Session>, source: Source, _: &mut Window, _: &mut Context<Self>) -> Self {
        Self { session, source }
    }
}
impl Render for Document {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        empty_state("No Document", "")
    }
}
