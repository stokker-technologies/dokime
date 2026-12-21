/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Reports Create

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Instant;

// Third Party Imports
use harmos_protocol::model::{FileMetadata, FileReference, History, Position, ReadCut};
use harmos_runtime::Identifier;
use prost::Message;
use sha2::{Digest, Sha256};
use uuid::Uuid;

// Local Imports
use super::{CycleReport, capture};
use crate::host::files::transfer;
use crate::host::storage::administration;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::CycleSummary;
use dokime_protocol::host::CyclesGetRequest;
use dokime_protocol::host::ReportsCreateRequest;
use dokime_protocol::host::ReportsCreateResponse;
use dokime_protocol::host::report_subject::Kind;
use dokime_storage::persisted::Scope;
use dokime_storage::{ExecutionCut, ExecutionState};

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Reports/Create";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// A Report's HTML, Rendered in Memory, and the File Reference Its Upload Publishes.
struct Rendered {
    html: Vec<u8>,
    reference: FileReference,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: ReportsCreateRequest) -> Result<ReportsCreateResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let receipt = crate::host::views::receipt(context, &request.request_id)?;
        let mut response = match request.subject.and_then(|subject| subject.kind) {
            Some(Kind::Execution(execution)) => {
                let cut = sealed(context, &execution).await?;
                ReportsCreateResponse {
                    resolved_at: Some(sealed_cut(context, &execution, cut.frontier)),
                    ..freeze(context, &execution).await?
                }
            }
            Some(Kind::Cycle(cycle)) => self::cycle(context, &cycle).await?,
            None => return Err(Error::Invalid("Create Report: Select Its Execution or Cycle".into())),
        };
        response.receipt = Some(receipt);
        Ok(response)
    })
    .await
}

/// The Sealed Execution's Report, Rendered and Retained Once by Its Seal or Its First Reader.
pub async fn freeze(context: &Context, execution: &str) -> Result<ReportsCreateResponse> {
    if let Some(frozen) = frozen(context, execution).await? {
        return Ok(frozen);
    }
    // The Host Settles Admitted Materialization After a Caller's Deadline Drops Its Receiver, Unless It Stops.
    let (owned, execution) = (context.clone(), execution.to_owned());
    let receiver = crate::host::stoppable_work(context, "Freeze Report", async move { materialize(&owned, &execution).await })?;
    receiver.await.map_err(|_| Error::Cancelled("Freeze Report: Reconnect After the Host Stops".into()))?
}

/// The Sealed Execution's Retained Report, Once It Was Frozen.
pub async fn frozen(context: &Context, execution: &str) -> Result<Option<ReportsCreateResponse>> {
    let (report, revision) = administration::message::<ReportsCreateResponse>(context, &execution_key(execution)).await?;
    Ok((!revision.is_empty()).then_some(report))
}

/// The Cycle's Report: Kept While Its Executions' Seals and the Cycle Stay the Same, Otherwise Rendered Again and
/// Replaced. The Report Replaced Before It Is Released Then, So a Download Started From It Still Finishes.
pub(crate) async fn cycle(context: &Context, cycle: &str) -> Result<ReportsCreateResponse> {
    let store = context.host.store();
    // A Cycle Report Embeds Its Executions' Frozen Captures, So Each Freezes First, Together, or Joins Its Seal's Freeze.
    let mut freezing = tokio::task::JoinSet::new();
    let mut digest = Sha256::new();
    for execution in store.cycle_executions(cycle)? {
        let cut = sealed(context, &execution).await?;
        digest.update(execution.as_bytes());
        digest.update(&cut.seal);
        let owned = context.clone();
        freezing.spawn(async move { freeze(&owned, &execution).await });
    }
    while let Some(frozen) = freezing.join_next().await {
        frozen.map_err(|_| Error::Cancelled("Create Report: Reconnect After the Host Stops".into()))??;
    }
    let state = crate::host::cycles::get::handle(context, CyclesGetRequest { name: cycle.into(), ..Default::default() }).await?;
    // The Observed Cursor Moves With Every Host Change, Report Files Included, So It Never Names a Different Cycle.
    let summary = CycleSummary {
        observed_cursor: None,
        ..state.cycle.unwrap_or_default()
    };
    digest.update(summary.encode_to_vec());
    let digest = digest.finalize().to_vec();
    let key = format!("cycle-report/{cycle}");
    let _admitted = context.reports.admit(&key).await;
    let (saved, revision) = administration::message::<CycleReport>(context, &key).await?;
    if !revision.is_empty() && saved.digest == digest {
        return saved.response.ok_or_else(|| Error::Precondition("Create Report: Restore the Cycle's Report".into()));
    }
    let started = Instant::now();
    let (mut response, file) = publish(context, Kind::Cycle(cycle.into())).await?;
    response.file = Some(file);
    let scope = Scope::Cycle(cycle).identifier()?;
    let replaced = CycleReport {
        digest,
        response: Some(response.clone()),
        previous: saved.response.and_then(|response| response.file),
    };
    let request_id = Uuid::now_v7().to_string();
    administration::replace(context, &key, scope, revision, &request_id, replaced.encode_to_vec()).await?;
    if let Some(released) = saved.previous {
        crate::host::files::delete::release(context, released, &format!("{request_id}/release")).await?;
    }
    tracing::info!(%cycle, creation_ms = started.elapsed().as_secs_f64() * 1000.0, "Report Created");
    Ok(response)
}

/* === Private Functions === */

/// Close Publishes the Outcome Before the Seal. Join Only That Execution's Finalization Within the Call's Deadline.
async fn sealed(context: &Context, execution: &str) -> Result<ExecutionCut> {
    let store = context.host.store();
    let cut = store.cut(execution)?;
    match cut.state {
        ExecutionState::Sealed => return Ok(cut),
        ExecutionState::Open => return Err(Error::Precondition("Create Report: Wait Until the Execution Is Sealed".into())),
        ExecutionState::Closed => {}
    }
    let failed = || Error::Precondition("Create Report: Check the Execution's Seal in the Host Diagnostics".into());
    let mut progress = context.host.progress(execution).map_err(|_| failed())?;
    progress.wait_for(|state| state.sealed).await.map_err(|_| failed())?;
    let cut = store.cut(execution)?;
    (cut.state == ExecutionState::Sealed).then_some(cut).ok_or_else(failed)
}

async fn materialize(context: &Context, execution: &str) -> Result<ReportsCreateResponse> {
    let _admitted = context.reports.admit(execution).await;
    if let Some(frozen) = frozen(context, execution).await? {
        return Ok(frozen);
    }
    let started = Instant::now();
    let (mut response, file) = publish(context, Kind::Execution(execution.into())).await?;
    response.file = Some(file);
    let response = administration::retain(context, &execution_key(execution), Scope::Execution(execution).identifier()?, &response).await?;
    let phase = Instant::now();
    context.host.store().retain_ranks(execution)?;
    tracing::debug!(phase = "ranks", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
    context.host.signal_change();
    tracing::info!(%execution, creation_ms = started.elapsed().as_secs_f64() * 1000.0, "Report Frozen");
    Ok(response)
}

/// Capture the Subject, Render It Into the Report Template and Upload the HTML as a New Native File.
async fn publish(context: &Context, subject: Kind) -> Result<(ReportsCreateResponse, FileReference)> {
    let (capture, resolved_at) = Box::pin(capture::collect(context, &subject)).await?;
    let metadata = capture.report.clone().ok_or_else(|| Error::Invalid("Create Report: Capture Its Metadata".into()))?;
    let phase = Instant::now();
    let template = context.host.report_template();
    let marker = b"<!-- DOKIME_REPORT_DATA -->";
    let insertion = template
        .windows(marker.len())
        .position(|window| window == marker)
        .ok_or_else(|| Error::Invalid("Create Report: Rebuild the Template with `mise run generate`".into()))?;
    let data = capture::encode(&capture)?;
    let html = [&template[..insertion], data.as_bytes(), &template[insertion + marker.len()..]].concat();
    let digest = Sha256::digest(&html).to_vec();
    tracing::debug!(phase = "template", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
    let scope = match &metadata.test_execution_id {
        Some(execution) => Scope::Execution(execution),
        None => Scope::Cycle(&metadata.test_cycle_id),
    }
    .identifier()?;
    let rendered = Rendered {
        reference: FileReference {
            metadata: Some(FileMetadata {
                id: format!("report/{}", Uuid::now_v7()),
                scope: Some(scope.to_string()),
                media_type: "text/html".into(),
                ..Default::default()
            }),
            length: html.len() as u64,
            sha256: digest,
            ..Default::default()
        },
        html,
    };
    let phase = Instant::now();
    let file = upload(context, &rendered, scope).await?;
    tracing::debug!(phase = "upload", elapsed_ms = phase.elapsed().as_secs_f64() * 1000.0, "Report Stage");
    let response = ReportsCreateResponse {
        report: Some(metadata),
        resolved_at: Some(resolved_at),
        ..Default::default()
    };
    Ok((response, file))
}

async fn upload(context: &Context, rendered: &Rendered, scope: Identifier) -> Result<FileReference> {
    let metadata = rendered.reference.metadata.clone().unwrap();
    transfer::publication(
        context,
        "Create Report",
        &format!("{ID}/{}", metadata.id),
        FileMetadata {
            scope: Some(scope.to_string()),
            expected_length: Some(rendered.reference.length),
            expected_sha256: Some(rendered.reference.sha256.clone()),
            ..metadata
        },
        |offset, data| {
            let start = offset as usize;
            data.copy_from_slice(&rendered.html[start..start + data.len()]);
            Ok(())
        },
        || context.host.shutting_down(),
    )
    .await
}

fn execution_key(execution: &str) -> String {
    format!("execution-report/{execution}")
}

/// The Cut a Sealed Execution's Report Captured: Its Fixed Frontier in Its Own History.
fn sealed_cut(context: &Context, execution: &str, frontier: u64) -> ReadCut {
    ReadCut {
        positions: vec![Position {
            history: Some(History {
                store: context.host.identity().backend_id,
                epoch: execution.into(),
            }),
            sequence: frontier,
        }],
        revisions: Vec::new(),
    }
}

/* === Tests === */

crate::native::unary!(ReportsCreateRequest, ReportsCreateResponse, context, "dokime.host.v1", "Reports", "Create");
