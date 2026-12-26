/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycles Seal

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Error, Result, host::Context};
use dokime_protocol::host::CyclesSealRequest;
use dokime_protocol::host::CyclesSealResponse;
use dokime_storage::ExecutionState;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Cycles/Seal";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Seal a Cycle: Its Unstarted Executions Seal as Not Run and It Admits No New Work.
///
/// Reports and evidence archives are made when asked for; sealing copies nothing.
pub async fn handle(context: &Context, request: CyclesSealRequest) -> Result<CyclesSealResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        if request.request_id.is_empty() {
            return Err(Error::Invalid("Seal Cycle: Supply a Request ID".into()));
        }
        let _guard = context.administration.lock().await;
        let mut cycle = crate::host::execution_state::cycle(context, &request.name).await?;
        if !cycle.sealed {
            let rows = crate::host::execution_state::snapshots(context, &request.name)?;
            for row in &rows {
                let execution = &row.execution.identifier;
                let controls = context.host.controls(execution)?;
                if controls.request_id.is_some()
                    || controls.running
                    || row.state != ExecutionState::Sealed && context.host.store().cut(execution)?.frontier != 0
                {
                    let (_, label, _) = context.host.store().execution_presentation(execution)?;
                    let running = if label.is_empty() { "Its Running Execution".into() } else { format!("Execution {label}") };
                    return Err(Error::Precondition(format!("Seal Cycle: Wait for {running} to Seal")));
                }
            }
            let now = crate::host::projection::timestamp(context.host.now_ns());
            for row in rows.iter().filter(|row| row.state != ExecutionState::Sealed) {
                context.host.store().seal_unstarted(&row.execution.identifier, now).await?;
            }
            cycle.sealed = true;
            cycle.updated_at = Some(now);
            crate::host::cycles::stored::save(context, &cycle).await?;
            crate::host::sync::ledger::record(context, [crate::host::sync::ledger::Change::cycle_sealed(&request.name)]).await?;
            context.host.signal_change();
            cycle = crate::host::execution_state::cycle(context, &request.name).await?;
        }
        let mut receipt = crate::host::views::receipt(context, &request.request_id)?;
        receipt.completed = true;
        Ok(CyclesSealResponse {
            seal: crate::host::paging::bytes(&cycle),
            receipt: Some(receipt),
            cycle: Some(cycle),
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(CyclesSealRequest, CyclesSealResponse, context, "dokime.host.v1", "Cycles", "Seal");
