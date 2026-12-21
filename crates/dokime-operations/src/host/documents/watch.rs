/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Documents Watch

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
use dokime_protocol::host::DocumentsGetRequest;
use dokime_protocol::host::DocumentsGetResponse;
use dokime_protocol::host::DocumentsWatchRequest;
use dokime_protocol::host::DocumentsWatchResponse;
use dokime_storage::ExecutionState;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Documents/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for DocumentsGetRequest {
    type Page = DocumentsGetResponse;
    type Frame = DocumentsWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Samples;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::documents::get::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let more = !page.next_page_token.is_empty();
        if more {
            self.at = page.resolved_at.clone();
            self.page_token = page.next_page_token;
        }
        let frame = DocumentsWatchResponse {
            frames: page.frames,
            resolved_at: page.resolved_at,
            opening,
            resync_required: None,
        };
        (frame, more)
    }

    fn restart(&mut self) {
        self.at = None;
        self.page_token.clear();
    }

    fn resync(failure: Failure) -> Self::Frame {
        DocumentsWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }

    async fn finished(&self, context: &Context) -> bool {
        let Some(scope) = &self.scope else { return false };
        if scope.execution_id.is_empty() {
            crate::host::execution_state::sealed(context, &scope.cycle_id).await.unwrap_or(false)
        } else {
            context.host.store().metadata(&scope.execution_id).is_ok_and(|cut| cut.state != ExecutionState::Open)
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: DocumentsWatchRequest) -> Result<Output<DocumentsWatchResponse>> {
    follow::follow(
        context,
        DocumentsGetRequest {
            scope: request.scope,
            structure_only: request.structure_only,
            card_ids: request.card_ids,
            page_token: request.page_token,
            max_bytes: request.max_bytes,
            max_frames: request.max_frames,
            at: request.at,
        },
    )
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(DocumentsWatchRequest, DocumentsWatchResponse, "dokime.host.v1", "Documents", "Watch");
