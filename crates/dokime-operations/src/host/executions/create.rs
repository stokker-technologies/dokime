/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Executions Create

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashSet;

// Third Party Imports
use harmos_protocol::host::PluginState;
use prost::Message;
use uuid::Uuid;

// Local Imports
use crate::host::{Context, cases, execution_state, views};
use crate::{Error, Result};
use dokime_protocol::host::CycleStatus;
use dokime_protocol::host::ExecutionMode;
use dokime_protocol::host::ExecutionsCreateRequest;
use dokime_protocol::host::ExecutionsCreateResponse;
use dokime_protocol::model::origin::Kind;
use dokime_storage::Execution;

/* === Constants === */

pub const ID: &str = "dokime.host.v1.Executions/Create";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub async fn handle(context: &Context, request: ExecutionsCreateRequest) -> Result<ExecutionsCreateResponse> {
    crate::host::complete(ID, context.settings.mutation_timeout, async {
        let administration = context.administration.lock().await;
        let cycle = execution_state::cycle(context, &request.parent).await?;
        if cycle.sealed || request.executions.is_empty() || request.executions.len() > context.settings.max_cases {
            return Err(Error::Invalid("Append Executions: Supply Bounded Bindings to an Unsealed Cycle".into()));
        }
        let mut identifiers = HashSet::new();
        let plugins = context.host.plugins().await?;
        let suites = crate::host::catalog_inventory::suites(&plugins)?;
        let operator = operator(&request.operator)?;
        let machine = context.host.identity().display_name;
        let mut prepared = Vec::new();
        for binding in &request.executions {
            if Uuid::parse_str(&binding.execution_id).is_err() || !identifiers.insert(&binding.execution_id) {
                return Err(Error::Invalid("Append Executions: Supply Unique Execution UUIDs".into()));
            }
            let case = cases::storage::read(context, &binding.case_id, Some(&request.parent)).await?;
            let label = case.metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default();
            let mut origin = case.origin.ok_or_else(|| Error::Invalid("Append Executions: Materialize the Selected Case".into()))?;
            let run = match origin.kind.as_mut() {
                Some(Kind::PluginRun(run)) => run,
                _ => return Err(Error::Invalid("Append Executions: Use PluginRun Cases; Import Evidence Separately".into())),
            };
            let plugin = plugins
                .iter()
                .find(|plugin| plugin.state == PluginState::Ready as i32 && plugin.name == run.plugin)
                .ok_or_else(|| Error::Precondition("Append Executions: Reconnect the Case's Plugin Before Admission".into()))?;
            let description = plugin
                .description
                .as_ref()
                .ok_or_else(|| Error::Precondition("Append Executions: Discover the Plugin Before Admission".into()))?;
            let catalog = description
                .declarations
                .as_ref()
                .ok_or_else(|| Error::Precondition("Append Executions: Discover the Plugin Catalog Before Admission".into()))?;
            crate::host::planning::admit(context, &suites, run, crate::host::files::default::Inputs::Frozen).await?;
            let origin = if catalog.digest != run.digest || description.started_at != run.started_at {
                let test_case = run.test_case.as_ref().unwrap();
                context.host.materialize(&run.plugin, &run.template, test_case.parameters.clone()).await?
            } else {
                origin
            };
            let Some(Kind::PluginRun(run)) = origin.kind.as_ref() else { unreachable!() };
            let streams =
                &run.test_case.as_ref().ok_or_else(|| Error::Invalid("Append Executions: Supply the Frozen TestCase".into()))?.streams;
            let catalog = super::streams::resolve(plugin, &plugins, streams)?.catalog;
            prepared.push((
                Execution {
                    identifier: binding.execution_id.clone(),
                    cycle: request.parent.clone(),
                    origin: Some(origin),
                    catalog: catalog.encode_to_vec(),
                    operator: operator.clone(),
                    machine: machine.clone(),
                    ..Default::default()
                },
                binding.case_id.clone(),
                label,
            ));
        }
        context.host.store().bind_executions(prepared.iter().map(|(execution, case, label)| (execution, case.as_str(), label.as_str())))?;
        context.host.signal_change();
        drop(administration);
        if cycle.continue_automatically && cycle.status != CycleStatus::Paused as i32 {
            for binding in &request.executions {
                context.host.start_existing(&binding.execution_id, ExecutionMode::Automatic, &operator).await?;
            }
        }
        let mut executions = Vec::with_capacity(request.executions.len());
        for binding in &request.executions {
            executions.push(execution_state::detail(context, &binding.execution_id).await?);
        }
        Ok(ExecutionsCreateResponse {
            executions,
            receipt: Some(views::receipt(context, &request.request_id)?),
        })
    })
    .await
}

/// Resolve the application-supplied display name before recording an execution.
pub fn operator(name: &str) -> Result<String> {
    let name = name.trim();
    let name = if name.is_empty() {
        ["USERNAME", "USER"]
            .into_iter()
            .filter_map(|key| std::env::var(key).ok())
            .map(|value| value.trim().to_owned())
            .find(|value| !value.is_empty())
            .unwrap_or_else(|| "Operator".into())
    } else {
        name.to_owned()
    };
    if name.chars().count() > 80 {
        return Err(Error::Invalid("Name the Operator: Supply at Most 80 Characters".into()));
    }
    Ok(name)
}

/* === Tests === */

crate::native::unary!(ExecutionsCreateRequest, ExecutionsCreateResponse, context, "dokime.host.v1", "Executions", "Create");
