/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Artifacts Watch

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
use dokime_protocol::host::content::ArtifactsListRequest;
use dokime_protocol::host::content::ArtifactsListResponse;
use dokime_protocol::host::content::ArtifactsWatchRequest;
use dokime_protocol::host::content::ArtifactsWatchResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.content.Artifacts/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for ArtifactsListRequest {
    type Page = ArtifactsListResponse;
    type Frame = ArtifactsWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Runtime;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::content::artifacts::list::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let more = !page.next_page_token.is_empty();
        if more {
            self.at = page.resolved_at.clone();
            self.page.get_or_insert_default().page_token = page.next_page_token;
        }
        let frame = ArtifactsWatchResponse {
            artifacts: page.artifacts,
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
        ArtifactsWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: ArtifactsWatchRequest) -> Result<Output<ArtifactsWatchResponse>> {
    follow::follow(
        context,
        ArtifactsListRequest {
            scope: request.scope,
            at: request.at,
            page: request.page,
        },
    )
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(ArtifactsWatchRequest, ArtifactsWatchResponse, "dokime.host.v1.content", "Artifacts", "Watch");
