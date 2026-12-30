/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Default Traceability a Plugin Contributes to Every Execution

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports
use ::harmos::sdk::{Visibility, plugin};

// Local Imports
use crate::message::Wire;
use crate::operations;
use crate::stream::Registration;
use crate::wire::model::{TraceabilityContribution, TraceabilityEntry};
use crate::wire::plugin::{TraceabilityReadRequest, TraceabilityReadResponse};
use crate::{Result, operation};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Entries the Host Writes Into Every Execution, Whichever Plugin Runs It.
///
/// The host reads them once per plugin start, so `read` may do expensive work such as querying hardware. Entry
/// identifiers are local to the plugin. A template replaces a default by writing its qualified identifier, `<plugin id>.<entry id>`.
pub struct Traceability(Registration);

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Traceability {
    pub fn new<H>(read: H) -> Self
    where
        H: for<'a> AsyncFn(&'a operations::Context) -> Result<Vec<TraceabilityEntry>> + Send + Sync + 'static,
    {
        Self(Box::new(move |registrar, executions, identifier| {
            let contribution = TraceabilityContribution {
                read: format!("{identifier}.traceability.read"),
            };
            let operation = operation::wire(
                contribution.read.clone(),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(_): Wire<TraceabilityReadRequest>| {
                    let entries = read(&operations::Context::invocation(transport, &executions)?).await?;
                    Ok(Wire(TraceabilityReadResponse { entries }))
                },
            );
            registrar.register(operation)?;
            registrar.register(plugin::Contribution(Wire(contribution)))
        }))
    }

    pub(crate) fn register(
        self, registrar: &mut plugin::Registrar<'_>, executions: crate::context::Executions, identifier: &str,
    ) -> Result<()> {
        (self.0)(registrar, executions, identifier)
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
