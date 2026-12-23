// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;

pub(super) fn options(host: &host::Session) -> Result<api::CallOptions, Status> {
    host.call_options().map_err(|e| Status::internal(e.to_string()))
}

pub(crate) struct Plan {
    pub cycle: api::CycleSummary,
    pub rows: Vec<Node>,
    pub sealed_cases: usize,
}

pub(crate) struct Node {
    pub case: api::CaseSummary,
    pub execution: Option<api::ExecutionDetail>,
    pub newest: bool,
    pub ordinal: usize,
    pub title: String,
}
impl Node {
    pub fn sealed(&self) -> bool {
        self.execution.as_ref().and_then(|e| e.summary.as_ref()).is_some_and(|s| s.state() != api::ExecutionState::Open)
    }
    /// Whether its evidence is sealed, so its report and archive can be made.
    pub fn evidence_sealed(&self) -> bool {
        self.execution.as_ref().and_then(|e| e.summary.as_ref()).is_some_and(|s| s.state() == api::ExecutionState::Sealed)
    }
    pub fn can_create(&self, cycle: &api::CycleSummary) -> bool {
        !cycle.sealed && (self.execution.is_none() || self.sealed())
    }
    pub fn id(&self) -> Option<&str> {
        Some(&self.execution.as_ref()?.summary.as_ref()?.execution_id)
    }
    pub fn key(&self) -> &str {
        self.id().unwrap_or(&self.case.case_id)
    }
    pub fn status(&self) -> model::Status {
        self.execution.as_ref().map_or_else(|| model::case_status(self.case.status()), model::execution_status)
    }
}

pub(crate) async fn executions(
    host: &host::Session, parent: &str, text: String, template_ids: Vec<String>,
) -> Result<Vec<api::ExecutionDetail>, Status> {
    let selection = api::ExecutionSelection {
        template_ids,
        archive: Some(api::ArchiveScope::All as i32),
        ..Default::default()
    };
    let filter = api::ExecutionFilter { text, ..Default::default() };
    let mut options = api::ExecutionsListOptions {
        context: options(host)?,
        at: None,
        page: Some(api::PageRequest { page_size: 256, ..Default::default() }),
    };
    let mut details = vec![];
    loop {
        let result =
            host.client().executions.list_with(parent, selection.clone(), filter.clone(), Default::default(), options.clone()).await?;
        details.extend(result.executions);
        if result.next_page_token.is_empty() {
            return Ok(details);
        }
        options.at = result.resolved_at;
        let token = &mut options.page.as_mut().unwrap().page_token;
        if *token == result.next_page_token {
            return Err(Status::data_loss("Execution page repeated"));
        }
        *token = result.next_page_token;
    }
}

pub(crate) async fn plan(host: host::Session, id: String) -> Result<Plan, Status> {
    let client = host.client();
    let context = options(&host)?;
    let (cycle, cases, executions) = tokio::try_join!(
        client.cycles.get_with(
            &id,
            api::CyclesGetOptions {
                context: context.clone(),
                ..Default::default()
            }
        ),
        client.cases.list_with(
            &id,
            api::CasesListOptions {
                context: context.clone(),
                ..Default::default()
            }
        ),
        executions(&host, &id, String::new(), vec![])
    )?;
    // Equal ordinals keep admission order, including when the host omits them.
    let summaries: Vec<_> = executions.iter().filter_map(|e| e.summary.clone()).collect();
    let mut details: HashMap<_, _> = executions.into_iter().filter_map(|e| Some((e.summary.as_ref()?.execution_id.clone(), e))).collect();
    let mut attempts = HashMap::new();
    let rows = model::rows(&cases.cases, &summaries)
        .into_iter()
        .map(|row| {
            let execution = row.execution.and_then(|s| details.remove(&s.execution_id));
            let title = row
                .case
                .metadata
                .as_ref()
                .filter(|m| !m.label.is_empty())
                .or_else(|| execution.as_ref()?.admitted_template.as_ref())
                .map(|m| m.label.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Case {}", row.ordinal));
            let ordinal = attempts.entry(&row.case.case_id).or_insert(0);
            *ordinal += 1;
            Node {
                ordinal: *ordinal,
                case: row.case.clone(),
                execution,
                newest: row.newest,
                title,
            }
        })
        .collect();
    Ok(Plan {
        sealed_cases: cases.cases.iter().filter(|case| model::sealed_case(case.status())).count(),
        cycle: cycle.cycle.ok_or_else(|| Status::not_found("Cycle unavailable"))?,
        rows,
    })
}

pub(super) type Lines = Vec<model::ParameterRow>;
pub(super) async fn parameters(
    host: host::Session, cycle: String, case: String, id: Option<String>, defs: &[dokime_sdk::Parameter],
) -> Result<Lines, Status> {
    let context = options(&host)?;
    let Some(id) = id else {
        let page = host.client().cases.parameters_with(case, cycle, api::CasesParametersOptions { context, ..Default::default() }).await?;
        return Ok(model::parameter_rows(&page.parameters.into_iter().filter_map(|p| Some((p.name, p.value?))).collect(), defs));
    };
    let read = |set| {
        host.client().executions.parameters_with(
            &id,
            set,
            api::ExecutionsParametersOptions {
                context: context.clone(),
                ..Default::default()
            },
        )
    };
    let (inputs, outputs) = tokio::try_join!(read(api::ExecutionParameterSet::Inputs), read(api::ExecutionParameterSet::Outputs))?;
    Ok(inputs
        .parameters
        .into_iter()
        .chain(outputs.parameters)
        .filter_map(|p| {
            let def = defs.iter().find(|d| d.metadata.as_ref().is_some_and(|m| m.identifier == p.name));
            let label = p.metadata.as_ref().or_else(|| def?.metadata.as_ref()).map(|m| m.label.as_str()).unwrap_or_default();
            let symbol = p
                .unit
                .as_ref()
                .map(|u| u.symbol.as_str())
                .filter(|u| !u.is_empty())
                .or_else(|| def.map(|d| d.unit.as_str()))
                .unwrap_or_default();
            Some(model::parameter_row(&p.name, label, symbol, &p.value?, def))
        })
        .collect())
}

/// One step or criterion of an execution, ready for the steps table.
pub(super) struct StepLine {
    pub label: String,
    pub status: model::Status,
    pub value: dokime_presentation::quantity::Quantity,
    pub limits: dokime_presentation::quantity::Quantity,
    pub duration: dokime_presentation::quantity::Quantity,
    pub message: String,
}

pub(super) async fn steps(host: host::Session, id: String) -> Result<Vec<StepLine>, Status> {
    let page = host
        .client()
        .executions
        .steps_with(
            id,
            api::ExecutionsStepsOptions {
                context: options(&host)?,
                ..Default::default()
            },
        )
        .await?;
    Ok(model::step_rows(&page, Some(&std::time::SystemTime::now().into()))
        .into_iter()
        .map(|r| {
            let label = if r.label.is_empty() {
                match r.record {
                    model::Record::Step(_) => "Step",
                    model::Record::Criterion(_) => "Criterion",
                }
                .to_owned()
            } else {
                r.label
            };
            StepLine {
                label,
                status: r.status,
                value: r.value,
                limits: r.limits,
                duration: r.duration.unwrap_or_default(),
                message: r.message.to_owned(),
            }
        })
        .collect())
}

pub(super) async fn control(h: host::Session, name: String, label: &str) -> Result<Option<String>, Status> {
    let context = options(&h)?;
    let executions = &h.client().executions;
    match label {
        "Start" => {
            executions
                .start_with(
                    name,
                    api::ExecutionMode::Automatic,
                    crate::settings::operator(),
                    api::ExecutionsStartOptions { context, ..Default::default() },
                )
                .await?;
        }
        "Stop" => {
            executions.stop_with(name, api::ExecutionsStopOptions { context, ..Default::default() }).await?;
        }
        _ => {
            let current = executions
                .get_with(
                    &name,
                    api::ExecutionsGetOptions {
                        context: context.clone(),
                        ..Default::default()
                    },
                )
                .await?;
            let mut value = current.value.ok_or_else(|| Status::not_found("Execution unavailable"))?;
            value.paused = label == "Pause";
            executions.set_with(name, value, current.revision, api::ExecutionsSetOptions { context, ..Default::default() }).await?;
        }
    }
    Ok(None)
}
