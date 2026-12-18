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
use prost::Message;

// Local Imports
use crate::{Resources, Result};
use dokime_protocol::host::evidence::RecordsAppendRequest;
use dokime_protocol::host::evidence::RecordsAppendResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.evidence.Records/Append";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(resources: &Resources, mut request: RecordsAppendRequest) -> Result<RecordsAppendResponse> {
    if resources.capturing_executions.is_empty() {
        if request.execution.is_empty() {
            request.execution = resources.execution.clone();
        }
        resources.check_action_scope(&request.execution, ID)?;
        return append(resources, request).await;
    }
    if !request.execution.is_empty() {
        resources.check_scope(&request.execution)?;
    }
    for execution in &resources.capturing_executions {
        resources.store.require_run_open(execution)?;
    }
    // Each Capturing Execution Admits Its Copy at Once, So a Fan-Out Costs One Save, Not One per Execution.
    let mut appends = tokio::task::JoinSet::new();
    for (index, execution) in resources.capturing_executions.iter().enumerate() {
        let mut target = resources.clone();
        target.execution = execution.clone();
        let mut request = request.clone();
        request.execution = execution.clone();
        appends.spawn(async move { (index, append(&target, request).await) });
    }
    let mut first = None;
    while let Some(joined) = appends.join_next().await {
        let (index, response) = joined.map_err(|error| crate::Error::Unavailable(format!("Append Record: {error}")))?;
        let response = response?;
        if index == 0 {
            first = Some(response);
        }
    }
    Ok(first.expect("Capturing Executions Are Nonempty"))
}

/* === Private Functions === */

async fn append(resources: &Resources, request: RecordsAppendRequest) -> Result<RecordsAppendResponse> {
    let source = request.source_at.as_ref().map(crate::resources::timestamp_ns).transpose()?;
    let (position, receipt) = resources
        .evidence_requested(
            ID,
            &request.request_id,
            &request.encode_to_vec(),
            &format!("record:{}", request.kind),
            request.encode_to_vec(),
            source,
        )
        .await?;
    let ordinal = resources.store.evidence_ordinal(&resources.execution, position)?;
    Ok(RecordsAppendResponse { ordinal, receipt: Some(receipt) })
}

/* === Tests === */

crate::native::unary!(RecordsAppendRequest, RecordsAppendResponse, resources, "dokime.host.v1.evidence", "Records", "Append");
