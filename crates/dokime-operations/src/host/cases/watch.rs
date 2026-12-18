/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cases Watch

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use harmos_protocol::model::Failure;

// Local Imports
use crate::Result;
use crate::host::follow::{self, Followed, Wakes};
use crate::host::{Context, Output};
use dokime_protocol::host::CasesListRequest;
use dokime_protocol::host::CasesListResponse;
use dokime_protocol::host::CasesWatchRequest;
use dokime_protocol::host::CasesWatchResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Cases/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for CasesListRequest {
    type Page = CasesListResponse;
    type Frame = CasesWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Evidence;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::cases::list::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let frame = CasesWatchResponse {
            cases: page.cases,
            resolved_at: page.resolved_at,
            opening,
            resync_required: None,
        };
        (frame, false)
    }

    fn restart(&mut self) {
        self.at = None;
    }

    fn resync(failure: Failure) -> Self::Frame {
        CasesWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: CasesWatchRequest) -> Result<Output<CasesWatchResponse>> {
    follow::follow(context, CasesListRequest { parent: request.parent, at: request.at }).await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(CasesWatchRequest, CasesWatchResponse, "dokime.host.v1", "Cases", "Watch");
