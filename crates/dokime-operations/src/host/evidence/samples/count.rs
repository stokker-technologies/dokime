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
use crate::Result;
use crate::host::Context;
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

pub async fn handle(context: &Context, request: SamplesCountRequest) -> Result<SamplesCountResponse> {
    let execution = context.resolve_execution(Some(request.execution.as_str()).filter(|execution| !execution.is_empty()), ID)?;
    if let Some(caller) = &context.caller {
        caller.check_action_scope(execution, ID)?;
    }
    let store = context.host.store();
    let (after, through) = store.step_range(execution, &request.step, store.accepted_frontier(execution)?)?;
    Ok(SamplesCountResponse {
        count: store.sample_count(execution, &request.stream, after, through)?,
    })
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SamplesCountRequest, SamplesCountResponse, context, "dokime.host.v1.evidence", "Samples", "Count");
