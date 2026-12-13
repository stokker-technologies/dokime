/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycles Set

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use harmos_protocol::model::Receipt;

use crate::host::RunAction;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::CycleStatus;
use dokime_protocol::host::CyclesGetRequest;
use dokime_protocol::host::CyclesSetRequest;
use dokime_protocol::host::CyclesSetResponse;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Cycles/Set";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: CyclesSetRequest) -> Result<CyclesSetResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let _guard = context.administration.lock().await;
        if request.request_id.is_empty() {
            return Err(Error::Invalid("Set Cycle: Supply a Request ID".into()));
        }
        let previous = crate::host::cycles::get::handle(
            context,
            CyclesGetRequest {
                name: request.name.clone(),
                ..Default::default()
            },
        )
        .await?;
        if previous.revision != request.expected_revision {
            // A Retried Request Whose Value Already Applied Succeeds Again; Any Other Change Must Read First.
            if request.value.is_some() && previous.value == request.value {
                return Ok(CyclesSetResponse {
                    revision: previous.revision,
                    value: previous.value,
                    receipt: Some(crate::host::views::receipt(context, &request.request_id)?),
                });
            }
            return Err(Error::Conflict("Set Cycle: Get Its Current Revision".into()));
        }
        let value = request.value.clone().ok_or_else(|| Error::Invalid("Set Cycle: Supply the Whole Writable Value".into()))?;
        let mut cycle = previous.cycle.unwrap();
        if cycle.sealed {
            return Err(Error::Precondition("Set Cycle: Select an Unsealed Cycle".into()));
        }
        if value.label.trim().is_empty() {
            return Err(Error::Invalid("Set Cycle: Supply a Nonempty Label".into()));
        }
        let mut changes = Vec::new();
        if cycle.metadata.as_ref().is_none_or(|metadata| metadata.label != value.label) {
            changes.push(crate::host::sync::ledger::Change::cycle_label(&request.name, &value.label));
        }
        if cycle.archived != value.archived {
            changes.push(crate::host::sync::ledger::Change::cycle_archived(&request.name, value.archived));
        }
        cycle.metadata.get_or_insert_default().label = value.label.clone();
        cycle.archived = value.archived;
        cycle.continue_automatically = value.continue_automatically;
        for row in crate::host::execution_state::snapshots(context, &request.name)? {
            let controls = context.host.controls(&row.execution.identifier)?;
            if controls.can_cancel && controls.paused != value.paused {
                context
                    .host
                    .control_execution(&row.execution.identifier, if value.paused { RunAction::Pause } else { RunAction::Resume })?;
            }
        }
        cycle.status = if value.paused { CycleStatus::Paused } else { CycleStatus::Ready } as i32;
        // The Receipt Covers the Write Itself; a Retry Answers With the Current Position, at or Past It.
        let receipt = super::stored::save(context, &cycle).await?;
        crate::host::sync::ledger::record(context, changes).await?;
        context.host.signal_change();
        Ok(CyclesSetResponse {
            revision: crate::host::paging::bytes(&value),
            value: Some(value),
            receipt: Some(Receipt {
                request_id: request.request_id,
                ..receipt
            }),
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(CyclesSetRequest, CyclesSetResponse, context, "dokime.host.v1", "Cycles", "Set");
