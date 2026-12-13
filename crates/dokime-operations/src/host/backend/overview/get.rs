/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Backend Overview Get

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use crate::host::views::{self, Unretained};
use crate::{Error, Result, host::Context};
use dokime_protocol::host::backend::{EvidenceCounts, OverviewGetRequest, OverviewGetResponse, RuntimeShellSnapshot};
use dokime_storage::{Tally, persisted::Scope};
use harmos_protocol::model::ReadCut;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.backend.Overview/Get";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: OverviewGetRequest) -> Result<OverviewGetResponse> {
    crate::host::complete(ID, context.settings.read_timeout, async {
        let (overview, cut, view) = resolve(context, request.at.as_ref(), shell(context)).await?;
        if let Some(view) = view {
            view.retain(context).await?;
        }
        Ok(OverviewGetResponse {
            overview: Some(overview),
            resolved_at: Some(cut),
        })
    })
    .await
}

/// The Overview Retained at `at`, or `current` With Its Cut and Its View, Not Yet Retained.
pub(crate) async fn resolve(
    context: &Context, at: Option<&ReadCut>, current: impl Future<Output = Result<RuntimeShellSnapshot>>,
) -> Result<(RuntimeShellSnapshot, ReadCut, Option<Unretained>)> {
    let owner = Scope::Root(&context.host.identity().backend_id).identifier()?;
    views::resolve(context, owner, &format!("{ID}/{}", context.host.identity().epoch), at, current).await
}

/// The Current Overview; Its Counts Come From the Store's Running Tally, Never a Pass Over Evidence or Telemetry.
pub(crate) async fn shell(context: &Context) -> Result<RuntimeShellSnapshot> {
    let cycle_summaries = crate::host::execution_state::cycles(context).await?;
    // Each Watch Borrow Ends With Its Own Statement: a Borrow Still Held While Another Is Taken Deadlocks Against a Queued
    // Writer, and a Held Tally Borrow Parks Every Evidence Commit Under the Store Lock.
    let observed_cursor = crate::host::execution_state::observed(context);
    let revision = *context.host.changes().borrow();
    let evidence_counts = counted(&context.host.store().tally().borrow());
    let reply = RuntimeShellSnapshot {
        session_id: context.host.identity().epoch,
        revision,
        shutting_down: context.host.shutting_down(),
        test_suite_count: context.host.suites()?.len() as u64,
        cycle_summaries,
        evidence_counts: Some(evidence_counts),
        observed_cursor: Some(observed_cursor),
        sync: Some(context.sync.status()),
        ..Default::default()
    };
    if reply.encoded_len() > context.settings.message_bytes {
        return Err(Error::Invalid("Get Runtime Shell: Reduce the Page Limit".into()));
    }
    Ok(reply)
}

pub(crate) fn counted(tally: &Tally) -> EvidenceCounts {
    let count = |kind: &str| tally.kinds.get(kind).copied().unwrap_or_default();
    EvidenceCounts {
        records: tally.kinds.iter().filter(|(kind, _)| kind.starts_with("record:")).map(|(_, count)| count).sum(),
        telemetry: tally.samples,
        prompts: count("prompt"),
        traceability: count("traceability"),
        ..Default::default()
    }
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(OverviewGetRequest, OverviewGetResponse, context, "dokime.host.v1.backend", "Overview", "Get");
