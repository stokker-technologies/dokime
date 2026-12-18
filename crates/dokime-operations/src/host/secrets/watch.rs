/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Secrets Watch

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
use dokime_protocol::host::SecretsListRequest;
use dokime_protocol::host::SecretsListResponse;
use dokime_protocol::host::SecretsWatchRequest;
use dokime_protocol::host::SecretsWatchResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Secrets/Watch";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Followed for SecretsListRequest {
    type Page = SecretsListResponse;
    type Frame = SecretsWatchResponse;
    const ID: &'static str = ID;
    const WAKES: Wakes = Wakes::Evidence;

    fn read(&self, context: &Context) -> impl Future<Output = Result<Self::Page>> + Send {
        crate::host::secrets::list::handle(context, self.clone())
    }

    fn frame(&mut self, page: Self::Page, opening: bool) -> (Self::Frame, bool) {
        let frame = SecretsWatchResponse {
            entries: page.entries,
            generation: page.generation,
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
        SecretsWatchResponse {
            resync_required: Some(failure),
            ..Default::default()
        }
    }
}

/* === Public Functions === */

pub async fn handle(context: &Context, request: SecretsWatchRequest) -> Result<Output<SecretsWatchResponse>> {
    follow::follow(context, SecretsListRequest { at: request.at }).await
}

/* === Private Functions === */

/* === Tests === */

crate::native::download!(SecretsWatchRequest, SecretsWatchResponse, "dokime.host.v1", "Secrets", "Watch");
