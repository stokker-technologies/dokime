/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Health Events Watch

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
use dokime_protocol::host::evidence::HealthEventsListRequest;
use dokime_protocol::host::evidence::HealthEventsListResponse;
use dokime_protocol::host::evidence::HealthEventsWatchRequest;
use dokime_protocol::host::evidence::HealthEventsWatchResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.HealthEvents/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for HealthEventsListRequest {
    type Page = HealthEventsListResponse;
    type Frame = HealthEventsWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Evidence;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::evidence::health_events::list::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let more = !page.next_page_token.is_empty();
        if more {
            self.at = page.resolved_at.clone();
            self.page.get_or_insert_default().page_token = page.next_page_token;
        }
        let frame = HealthEventsWatchResponse {
            events: page.events,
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
        HealthEventsWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: HealthEventsWatchRequest) -> Result<Output<HealthEventsWatchResponse>> {
    follow::follow(
        context,
        HealthEventsListRequest {
            selection: request.selection,
            at: request.at,
            page: request.page,
        },
    )
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(HealthEventsWatchRequest, HealthEventsWatchResponse, "dokime.host.v1.evidence", "HealthEvents", "Watch");
