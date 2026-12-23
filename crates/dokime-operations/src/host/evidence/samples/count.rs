/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Resources, Result};
use dokime_protocol::host::evidence::SamplesCountRequest;
use dokime_protocol::host::evidence::SamplesCountResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Samples/Count";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(resources: &Resources, request: SamplesCountRequest) -> Result<SamplesCountResponse> {
    let execution = if request.execution.is_empty() { &resources.execution } else { &request.execution };
    resources.check_action_scope(execution, ID)?;
    let store = &resources.store;
    let (after, through) = store.step_range(execution, &request.step, store.accepted_frontier(execution)?)?;
    Ok(SamplesCountResponse {
        count: store.sample_count(execution, &request.stream, after, through)?,
    })
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SamplesCountRequest, SamplesCountResponse, resources, "dokime.host.v1.evidence", "Samples", "Count");
