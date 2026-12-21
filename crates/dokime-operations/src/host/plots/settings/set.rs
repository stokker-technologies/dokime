/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plots Settings Set

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use prost::Message;

// Local Imports
use crate::host::documents::plot::TRACED;
use crate::host::storage::administration;
use crate::{Error, Result, host::Context};
use dokime_protocol::host::plots::PlotSettingsValue;
use dokime_protocol::host::plots::SettingsSetRequest;
use dokime_protocol::host::plots::SettingsSetResponse;
use dokime_protocol::model::Downsample;
use dokime_protocol::model::card;
use dokime_storage::persisted::Scope;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.plots.Settings/Set";

/// The traces one plot carries, so a saved view stays a readable chart.
const MAX_TRACES: usize = 16;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: SettingsSetRequest) -> Result<SettingsSetResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let scope = request.scope.as_ref().ok_or_else(|| Error::Invalid("Set Plot Settings: Select Its Document Scope".into()))?;
        if !scope.execution_id.is_empty() {
            crate::host::evidence::require_open_execution(context, &scope.execution_id)?;
        }
        let value = request.value.as_ref().ok_or_else(|| Error::Invalid("Set Plot Settings: Supply the Whole Writable Value".into()))?;
        if value.display_points == Some(0) || Downsample::try_from(value.downsample).is_err() {
            return Err(Error::Invalid("Set Plot Settings: Select a Positive Resolution and Declared Technique".into()));
        }
        let document = crate::host::documents::current::current_document(context, scope, &context.host.store(), None).await?.document;
        let mut sections = document.sections.iter().collect::<Vec<_>>();
        let mut found = None;
        while let Some(section) = sections.pop() {
            for card in section.leaf_cards() {
                if let Some(card::Body::Plot(plot)) = card.body.as_ref()
                    && plot.metadata.as_ref().is_some_and(|metadata| metadata.identifier == request.plot_id)
                {
                    found = Some(plot.kind);
                }
            }
            sections.extend(section.sections.iter());
        }
        let kind = found.ok_or_else(|| Error::Invalid("Set Plot Settings: Select a Plot ID from This Document".into()))?;
        if !value.traces.is_empty() && !TRACED.iter().any(|traced| *traced as i32 == kind) {
            return Err(Error::Invalid("Set Plot Settings: Add Traces Only to Time Series, XY and Trajectory Plots".into()));
        }
        if value.traces.len() > MAX_TRACES || value.traces.iter().any(|trace| trace.y.is_none()) {
            return Err(Error::Invalid(format!("Set Plot Settings: Supply At Most {MAX_TRACES} Traces, Each With One Y Value")));
        }
        if value.traces.iter().any(|trace| trace.z.is_some()) {
            return Err(Error::Invalid("Set Plot Settings: Remove Z Values from Editable Traces".into()));
        }
        let key = super::key(scope, &request.plot_id);
        let (saved, receipt) = administration::replace(
            context,
            &key,
            if scope.execution_id.is_empty() { Scope::Cycle(&scope.cycle_id) } else { Scope::Execution(&scope.execution_id) }
                .identifier()?,
            request.expected_revision,
            &request.request_id,
            value.encode_to_vec(),
        )
        .await?;
        let payload = saved.payload;
        let revision = saved.revision;
        let value = PlotSettingsValue::decode(payload.as_slice())?;
        context.host.signal_change();
        Ok(SettingsSetResponse {
            value: Some(value),
            revision,
            receipt: Some(receipt),
        })
    })
    .await
}

/* === Private Functions === */

/* === Tests === */

crate::native::unary!(SettingsSetRequest, SettingsSetResponse, context, "dokime.host.v1.plots", "Settings", "Set");
