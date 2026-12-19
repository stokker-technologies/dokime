// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use super::*;
use dokime_presentation::{format, records};
use dokime_sdk::EvidenceScope;

pub(super) fn options(host: &host::Session) -> Result<api::CallOptions, Status> {
    host.call_options().map_err(|e| Status::internal(e.to_string()))
}

pub(super) struct Plan {
    pub cycle: api::CycleSummary,
    pub rows: Vec<Node>,
}

pub(super) struct Node {
    pub case: api::CaseSummary,
    pub execution: Option<api::ExecutionDetail>,
    pub newest: bool,
    pub ordinal: usize,
    pub title: String,
}
impl Node {
    pub fn id(&self) -> Option<&str> {
        Some(&self.execution.as_ref()?.summary.as_ref()?.execution_id)
    }
    pub fn key(&self) -> &str {
        self.id().unwrap_or(&self.case.case_id)
    }
    pub fn status(&self) -> &'static str {
        self.execution.as_ref().map_or_else(|| model::case_label(self.case.status()), model::execution_label)
    }
}

pub(super) async fn plan(host: host::Session, id: String) -> Result<Plan, Status> {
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
        async {
            let mut at = None;
            let mut token = String::new();
            let mut details = Vec::new();
            loop {
                let page = client
                    .executions
                    .list_with(
                        &id,
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        api::ExecutionsListOptions {
                            context: context.clone(),
                            at,
                            page: Some(api::PageRequest {
                                page_size: 256,
                                page_token: token.clone(),
                                ..Default::default()
                            }),
                        },
                    )
                    .await?;
                details.extend(page.executions);
                if page.next_page_token.is_empty() {
                    break;
                }
                if page.next_page_token == token {
                    return Err(Status::data_loss("Repeated execution page"));
                }
                token = page.next_page_token;
                at = page.resolved_at;
            }
            Ok(details)
        }
    )?;
    // Equal ordinals keep admission order, including when the host omits them.
    let summaries: Vec<_> = executions.iter().filter_map(|e| e.summary.clone()).collect();
    let mut details: HashMap<_, _> = executions.into_iter().filter_map(|e| Some((e.summary.as_ref()?.execution_id.clone(), e))).collect();
    let rows = model::rows(&cases.cases, &summaries)
        .into_iter()
        .map(|row| {
            let execution = row.execution.and_then(|s| details.remove(&s.execution_id));
            let title = execution
                .as_ref()
                .and_then(|e| e.admitted_template.as_ref())
                .or(row.case.metadata.as_ref())
                .map(|m| m.label.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Case {}", row.ordinal));
            Node {
                case: row.case.clone(),
                execution,
                newest: row.newest,
                ordinal: row.ordinal,
                title,
            }
        })
        .collect();
    Ok(Plan {
        cycle: cycle.cycle.ok_or_else(|| Status::not_found("Cycle unavailable"))?,
        rows,
    })
}

pub(super) type Lines = Vec<(String, String)>;
pub(super) async fn parameters(host: host::Session, cycle: String, case: String, id: Option<String>) -> Result<Lines, Status> {
    let context = options(&host)?;
    let Some(id) = id else {
        let page = host.client().cases.parameters_with(case, cycle, api::CasesParametersOptions { context, ..Default::default() }).await?;
        return Ok(model::parameter_rows(&page.parameters.into_iter().filter_map(|p| Some((p.name, p.value?))).collect(), &[]));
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
            let label = p.metadata.map(|m| m.label).filter(|s| !s.is_empty()).unwrap_or_else(|| format::title(&p.name));
            Some((format::unit(&label, p.unit.as_ref().map_or("", |u| &u.symbol)), format::value(&p.value?, None)))
        })
        .collect())
}

pub(super) async fn steps(host: host::Session, id: String) -> Result<Lines, Status> {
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
            } else {
                r.label
            };
            let status = [r.status, r.duration.as_deref().unwrap_or_default(), r.message]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            (label.into(), status)
        })
        .collect())
}

async fn schemas(host: &host::Session, id: &str) -> Result<records::Schemas, Status> {
    let mut query = api::ExecutionsSchemasGetOptions {
        context: options(host)?,
        ..Default::default()
    };
    let mut pages = vec![];
    loop {
        let page = host.client().executions.schemas.get_with(id, query.clone()).await?;
        let token = page.next_page_token.clone();
        query.at = page.resolved_at.clone();
        pages.push(page);
        if token.is_empty() {
            return records::Schemas::new(&pages).map_err(Status::data_loss);
        }
        query.page = Some(api::PageRequest { page_token: token, ..Default::default() });
    }
}

pub(super) async fn records(
    host: host::Session, id: String, descriptors: std::sync::Arc<tokio::sync::OnceCell<records::Schemas>>,
) -> Result<Lines, Status> {
    let mut query = api::EvidenceRecordsListOptions {
        context: options(&host)?,
        latest: Some(true),
        page: Some(api::PageRequest { page_size: 256, ..Default::default() }),
        ..Default::default()
    };
    query.selection.get_or_insert_default().scope = Some(EvidenceScope {
        execution_id: Some(id.clone()),
        ..Default::default()
    });
    let page = host.client().evidence.records.list_with("", query).await?;
    let schemas = if page.records.iter().any(|r| records::message(r).is_empty()) {
        descriptors.get_or_try_init(|| schemas(&host, &id)).await.ok()
    } else {
        None
    };
    Ok(page
        .records
        .iter()
        .rev()
        .map(|r| {
            let message = records::message(r);
            let body = if !message.is_empty() {
                message.to_owned()
            } else if let Some(m) = schemas.and_then(|s| s.decode(r).ok()) {
                records::fields(&m).iter().map(|(name, v)| format!("{}  {v}", format::title(name))).collect::<Vec<_>>().join(" · ")
            } else {
                "Record details unavailable".into()
            };
            (records::level(r).into(), body)
        })
        .collect())
}

pub(super) async fn control(h: host::Session, name: String, label: &str) -> Result<Option<String>, Status> {
    let context = options(&h)?;
    let executions = &h.client().executions;
    match label {
        "Start" => {
            executions
                .start_with(name, api::ExecutionMode::Automatic, api::ExecutionsStartOptions { context, ..Default::default() })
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
