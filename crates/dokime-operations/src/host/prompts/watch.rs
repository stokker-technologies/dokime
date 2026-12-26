/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Prompts Watch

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
use dokime_protocol::host::PromptsListRequest;
use dokime_protocol::host::PromptsListResponse;
use dokime_protocol::host::PromptsWatchRequest;
use dokime_protocol::host::PromptsWatchResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Prompts/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for PromptsListRequest {
    type Page = PromptsListResponse;
    type Frame = PromptsWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Evidence;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::prompts::list::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let more = !page.next_page_token.is_empty();
        if more {
            self.at = page.resolved_at.clone();
            self.page.get_or_insert_default().page_token = page.next_page_token;
        }
        let frame = PromptsWatchResponse {
            prompts: page.prompts,
            resolved_at: page.resolved_at,
            opening,
            resync_required: None,
        };
        (frame, more)
    }

    fn restart(&mut self) {
        self.at = None;
        // A Pending-Only List Is Whole and Takes No Page Controls.
        if let Some(page) = &mut self.page {
            page.page_token.clear();
        }
    }

    fn resync(failure: Failure) -> Self::Frame {
        PromptsWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: PromptsWatchRequest) -> Result<Output<PromptsWatchResponse>> {
    follow::follow(
        context,
        PromptsListRequest {
            parent: request.parent,
            cycle_id: request.cycle_id,
            execution_id: request.execution_id,
            pending_only: request.pending_only,
            at: request.at,
            page: request.page,
        },
    )
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(PromptsWatchRequest, PromptsWatchResponse, "dokime.host.v1", "Prompts", "Watch");
