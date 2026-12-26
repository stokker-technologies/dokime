/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Executions Watch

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
use dokime_protocol::host::ExecutionsListRequest;
use dokime_protocol::host::ExecutionsListResponse;
use dokime_protocol::host::ExecutionsWatchRequest;
use dokime_protocol::host::ExecutionsWatchResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Executions/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for ExecutionsListRequest {
    type Page = ExecutionsListResponse;
    type Frame = ExecutionsWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Evidence;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::executions::list::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let more = !page.next_page_token.is_empty();
        if more {
            self.at = page.resolved_at.clone();
            self.page.get_or_insert_default().page_token = page.next_page_token;
        }
        let frame = ExecutionsWatchResponse {
            executions: page.executions,
            outcome_counts: page.outcome_counts,
            resolved_at: page.resolved_at,
            opening,
            resync_required: None,
        };
        (frame, more)
    }

    fn restart(&mut self) {
        self.at = None;
        self.page.get_or_insert_default().page_token.clear();
    }

    fn resync(failure: Failure) -> Self::Frame {
        ExecutionsWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: ExecutionsWatchRequest) -> Result<Output<ExecutionsWatchResponse>> {
    follow::follow(
        context,
        ExecutionsListRequest {
            parent: request.parent,
            selection: request.selection,
            filter: request.filter,
            order: request.order,
            at: request.at,
            page: request.page,
        },
    )
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(ExecutionsWatchRequest, ExecutionsWatchResponse, "dokime.host.v1", "Executions", "Watch");
