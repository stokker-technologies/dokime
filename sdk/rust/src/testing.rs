/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// In-Process Template Harness

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    any::Any,
    collections::{BTreeMap, HashMap},
    fmt, mem, process,
    sync::{Arc, Mutex, Weak},
};

// Third Party Imports
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage};
use prost_types::{self, Timestamp};

// Local Imports
use crate::client::JudgedCheck;
use crate::client::queries::Selector;
use crate::columns;
use crate::context::{Execution, Local, LocalHost, timestamp, timestamp_ns};
use crate::operation::FutureResult;
use crate::plugin::{CriteriaEvaluateResponse, Window};
use crate::rows::StreamType;
use crate::stream::Sampler;
use crate::template::{Names, Parts};
use crate::wire::host::evidence::{
    CapturedRecord, LogsAppendRequest, LogsAppendResponse, RecordsAppendRequest, RecordsAppendResponse, RecordsListRequest,
    RecordsListResponse, SamplesAppendRequest, SamplesAppendResponse, SamplesCountRequest, SamplesCountResponse,
};
use crate::wire::host::executions::{ProgressGetRequest, ProgressGetResponse, ProgressSetRequest, ProgressSetResponse};
use crate::wire::host::{
    BackendEnvironmentRequest, BackendEnvironmentResponse, EvidenceStatisticsRequest, EvidenceStatisticsResponse, PromptsCreateRequest,
    PromptsCreateResponse, Statistics,
};
use crate::{
    Classification, Context, Error, ExactNumber, ExecutionProgressValue, Origin, Parameters, PluginRun, Prompt, Result, Severity,
    Termination,
};
use crate::{Value, origin, parameter_expression, plugin::Plugin, value};
use harmos_protocol::host::{TimeGetRequest, TimeGetResponse, TimeSleepRequest, TimeSleepResponse};

/* === Constants === */

const EXECUTION: &str = "testing";
const RESPONDER: &str = "dokime.testing";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// Run One Template In-Process Against an In-Memory Host With a Controlled Clock.
///
/// Fields left at their defaults run the template's declared parameter defaults, answer every
/// question with its first choice, submit every form as it opened and start the clock at zero.
pub struct Harness {
    pub plugin: Plugin,
    pub template: String,
    /// The case's parameters, as in `CaseParameters::of(SweepParameters { .. })`; by default every parameter's declared default.
    pub parameters: CaseParameters,
    pub answers: Vec<Answer>,
    pub start: Timestamp,
}

/// What One Harness Run Captured; Nothing Outlives the Report.
pub struct Report {
    termination: Termination,
    failure: Option<Error>,
    criteria: Vec<Evaluated>,
    records: Vec<Recorded>,
    samples: Vec<Sampled>,
    logs: Vec<Logged>,
    prompts: Vec<Prompted>,
    progress: Option<ExecutionProgressValue>,
    now_ns: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Evaluated {
    pub criterion: String,
    pub passed: bool,
    /// What it judged, each with its own verdict; none when it answered pass or fail alone.
    pub checks: Vec<JudgedCheck>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Logged {
    pub step: String,
    pub severity: Severity,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prompted {
    pub step: String,
    pub prompt: String,
    /// The choice taken; empty for a submitted form and a cancelled prompt.
    pub choice: String,
    pub cancelled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sample<T> {
    pub step: String,
    pub at: Timestamp,
    pub value: T,
}

/// The parameters of the one case a harness runs: `CaseParameters::of(SweepParameters { .. })`, or every default.
#[derive(Default)]
pub struct CaseParameters(HashMap<String, Value>);

pub(crate) struct Selected {
    pub plugin: String,
    pub state: Arc<dyn Any + Send + Sync>,
    pub names: Arc<Names>,
    pub template: Parts,
    pub requirements: Vec<&'static str>,
    pub samplers: Vec<Sampler>,
    pub written: BTreeMap<String, StreamType>,
}

/// A scripted answer to one prompt, named by its identifier such as `oven.oven.soak.inspection`.
#[derive(Clone)]
pub struct Answer {
    pub prompt: String,
    pub reply: Reply,
}

#[derive(Clone)]
struct Recorded {
    step: String,
    kind: String,
    payload: Vec<u8>,
    at_ns: i64,
}

#[derive(Clone)]
struct Sampled {
    stream: String,
    step: String,
    payload: Vec<u8>,
    at_ns: i64,
}

struct Memory {
    plugin_state: Arc<dyn Any + Send + Sync>,
    names: Arc<Names>,
    me: Weak<Memory>,
    execution: Arc<Execution>,
    requirements: Vec<&'static str>,
    answers: HashMap<String, Reply>,
    observers: Vec<(Sampler, i64)>,
    written: BTreeMap<String, StreamType>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    now_ns: i64,
    step: String,
    due_ns: Vec<i64>,
    sequences: Vec<u64>,
    records: Vec<Recorded>,
    samples: Vec<Sampled>,
    logs: Vec<Logged>,
    prompts: Vec<Prompted>,
    progress: Option<ExecutionProgressValue>,
    revision: u64,
}

/* === Enums === */

/// What the operator does with a prompt.
#[derive(Clone)]
pub enum Reply {
    Choose(String),
    Submit(HashMap<String, Value>),
    Cancel,
}

/* === Traits === */

/* === Implementations === */

impl Reply {
    /// Submit a form with these values, as in `Reply::of(Inspection { passed: true, ..Default::default() })`.
    pub fn of(form: impl Prompt) -> Self {
        let mut values = HashMap::new();
        form.write(&mut values);
        Self::Submit(values)
    }
}

impl CaseParameters {
    pub fn of(parameters: impl Parameters) -> Self {
        let mut values = HashMap::new();
        parameters.write(&mut values);
        Self(values)
    }
}

impl Harness {
    pub fn new(plugin: Plugin, template: impl Into<String>) -> Self {
        Self {
            plugin,
            template: template.into(),
            parameters: CaseParameters::default(),
            answers: Vec::new(),
            start: Timestamp::default(),
        }
    }

    /// Materialize, Initialize, Run Each Step and Criterion, Then Clean Up, Like the Host.
    pub async fn run(self) -> Result<Report> {
        let Selected {
            plugin,
            state: plugin_state,
            names,
            template,
            requirements,
            samplers,
            written,
        } = self.plugin.assemble().into_testing(&self.template)?;
        let CaseParameters(overrides) = self.parameters;
        let answers = self.answers.into_iter().map(|answer| (answer.prompt, answer.reply)).collect();
        let origin_ns = self.start.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(self.start.nanos));
        let Parts {
            definition,
            procedure,
            initialize,
            cleanup,
            producers: _,
        } = template;
        let identifier = definition.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();

        // Resolve Parameters and Materialize the Frozen Case.
        let mut resolved = HashMap::new();
        for parameter in &definition.parameters {
            let name = parameter.metadata.as_ref().map(|metadata| metadata.identifier.clone()).unwrap_or_default();
            let value = match overrides.get(&name) {
                Some(value) => value.clone(),
                None => literal(parameter.expression.clone())
                    .ok_or_else(|| Error::Invalid(format!("Test Template: Supply Parameter {name} With CaseParameters::of")))?,
            };
            resolved.insert(name, value);
        }
        if let Some(unknown) = overrides.keys().find(|name| !resolved.contains_key(*name)) {
            return Err(Error::Invalid(format!("Test Template: Remove Undeclared Parameter {unknown}")));
        }
        let case = procedure.bind(&resolved)?.message;
        let bound = procedure.rebind(&case)?;

        // Observers of the Case's Streams Sample From Their First Due Interval.
        let observers = samplers
            .into_iter()
            .filter(|sampler| sampler.streams.iter().any(|stream| case.streams.contains(&stream.identifier)))
            .map(|sampler| {
                let interval_ns = i64::try_from(sampler.interval.as_nanos()).unwrap_or(i64::MAX).max(1);
                (sampler, interval_ns)
            })
            .collect::<Vec<_>>();
        let origin = Origin {
            kind: Some(origin::Kind::PluginRun(PluginRun {
                test_case: Some(case.clone()),
                plugin,
                template: identifier,
                ..Default::default()
            })),
        };
        let execution = Execution::new(case.clone(), origin);
        execution.procedure.get_or_init(|| procedure.clone());
        let due_ns = observers.iter().map(|(_, interval_ns)| origin_ns.saturating_add(*interval_ns)).collect();
        let sequences = vec![0; observers.len()];
        let host = Arc::new_cyclic(|me| Memory {
            plugin_state,
            names,
            me: me.clone(),
            execution: execution.clone(),
            requirements,
            answers,
            observers,
            written,
            state: Mutex::new(State {
                now_ns: origin_ns,
                sequences,
                due_ns,
                ..State::default()
            }),
        });

        // Initialize, Then Each Frozen Step and Criterion in Order.
        let mut failure = None;
        let mut evaluated = Vec::new();
        let initialized = match &initialize {
            Some(initialize) => initialize.execute(&host.context("", 1)).await,
            None => Ok(()),
        };
        let initialized = match initialized {
            Ok(()) => true,
            Err(error) => {
                failure = Some(error);
                false
            }
        };
        if initialized && failure.is_none() {
            for step in &bound.steps {
                let declared = procedure.steps.iter().find(|declared| declared.identifier == step.operation);
                let retries = declared.and_then(|declared| declared.policy.as_ref()?.retries.as_ref());
                let attempts = retries.map_or(1, |retries| retries.total_attempts.max(1));
                let delay = retries.map_or(0, |retries| i64::try_from(retries.initial.as_nanos()).unwrap_or(i64::MAX));
                let mut attempt = 1;
                let result = loop {
                    match step.handler.execute(&host.context(&step.identifier, attempt)).await {
                        Err(_) if declared.is_some_and(|declared| declared.replay_safe) && attempt < attempts => {
                            host.advance(delay).await?;
                            attempt += 1;
                        }
                        result => break result,
                    }
                };
                if let Err(error) = result {
                    failure = Some(error);
                    break;
                }
            }
        }
        if failure.is_none() {
            for criterion in &bound.criteria {
                let answer = criterion.handler.execute(&host.context("", 1)).await;
                let verdict = answer.and_then(|answer| CriteriaEvaluateResponse { answer: Some(answer) }.verdict().map_err(Error::Invalid));
                match verdict {
                    Ok(verdict) => evaluated.push(Evaluated {
                        criterion: criterion.identifier.clone(),
                        passed: verdict.passed,
                        checks: verdict.checks,
                    }),
                    Err(error) => {
                        failure = Some(error);
                        break;
                    }
                }
            }
        }
        let mut termination = match &failure {
            None => Termination::Completed,
            Some(Error::Failure(failure)) if failure.classification == Classification::Cancelled as i32 => Termination::Stopped,
            Some(_) => Termination::Failed,
        };
        // Cleanup Follows Attempted Initialization and Retains Its Partial State.
        if let Some(cleanup) = &cleanup {
            let context = host.context("", 1).with_termination(termination as i32)?;
            if let Err(error) = cleanup.execute(&context).await {
                termination = Termination::Interrupted;
                failure.get_or_insert(error);
            }
        }
        // Sampling Ends With the Execution, Closing Each Observer's Instance.
        for (sampler, _) in &host.observers {
            if let Err(error) = sampler.sample.stop().await {
                failure.get_or_insert(error);
            }
        }
        execution.clear()?;
        let state = mem::take(&mut *host.state.lock().map_err(|_| poisoned())?);
        Ok(Report {
            termination,
            failure,
            criteria: evaluated,
            records: state.records,
            samples: state.samples,
            logs: state.logs,
            prompts: state.prompts,
            progress: state.progress,
            now_ns: state.now_ns,
        })
    }
}

impl Report {
    /// Completed With Every Evaluated Criterion Passing; No Criteria Means Not Evaluated.
    pub fn passed(&self) -> bool {
        self.termination == Termination::Completed && !self.criteria.is_empty() && self.criteria.iter().all(|criterion| criterion.passed)
    }
    pub fn termination(&self) -> Termination {
        self.termination
    }
    pub fn failure(&self) -> Option<&Error> {
        self.failure.as_ref()
    }
    pub fn criteria(&self) -> &[Evaluated] {
        &self.criteria
    }
    /// The records written under one declaration, as in `report.records(LoadPoint::record())`.
    pub fn records<T: crate::Record>(&self, record: impl Selector<T>) -> Result<Vec<T>> {
        let selector = record.selector();
        let records = self.records.iter().filter(|record| selects(&selector, &record.kind));
        records.map(|record| crate::payload::decode(&record.payload)).collect()
    }
    /// The rows observers answered or steps wrote for one stream, as in `report.samples(Rail::stream())`.
    pub fn samples<T: crate::Stream>(&self, stream: impl Selector<T>) -> Result<Vec<Sample<T>>> {
        let selector = stream.selector();
        let samples = self.samples.iter().filter(|sample| selects(&selector, &sample.stream));
        samples
            .map(|sample| {
                Ok(Sample {
                    step: sample.step.clone(),
                    at: timestamp(sample.at_ns),
                    value: crate::payload::decode(&sample.payload)?,
                })
            })
            .collect()
    }
    pub fn logs(&self) -> &[Logged] {
        &self.logs
    }
    pub fn prompts(&self) -> &[Prompted] {
        &self.prompts
    }
    pub fn progress(&self) -> Option<&ExecutionProgressValue> {
        self.progress.as_ref()
    }
    pub fn now(&self) -> Timestamp {
        timestamp(self.now_ns)
    }
}

impl fmt::Debug for Report {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Report")
            .field("termination", &self.termination)
            .field("failure", &self.failure)
            .field("criteria", &self.criteria)
            .field("records", &self.records.len())
            .field("samples", &self.samples.len())
            .field("logs", &self.logs)
            .field("prompts", &self.prompts)
            .field("progress", &self.progress)
            .finish()
    }
}

impl Memory {
    fn context(&self, step: &str, attempt: u32) -> Context {
        if let Ok(mut state) = self.state.lock() {
            state.step = step.into();
        }
        self.invocation(attempt)
    }

    fn invocation(&self, attempt: u32) -> Context {
        let host: Arc<dyn LocalHost> = self.me.upgrade().expect("Testing Host Outlives Its Contexts");
        let local = Local { host, scope: EXECUTION.into(), attempt };
        let mut context = Context::local(local, self.execution.clone(), self.plugin_state.clone());
        context.names = self.names.clone();
        context
    }

    // Advance Virtual Time; Before the Wait Settles, Each Observer Answers One Window of Every Sample Due by Its End.
    async fn advance(&self, duration_ns: i64) -> Result<()> {
        let (step, grants) = {
            let mut state = self.state.lock().map_err(|_| poisoned())?;
            let target = state.now_ns.saturating_add(duration_ns.max(0));
            state.now_ns = target;
            let mut grants = Vec::new();
            for (index, (_, period)) in self.observers.iter().enumerate() {
                let first = state.due_ns[index];
                if first > target {
                    continue;
                }
                let count = (target - first) / period + 1;
                state.due_ns[index] = first.saturating_add(count.saturating_mul(*period));
                grants.push((index, first, count as u64, state.sequences[index] + 1));
                state.sequences[index] += count as u64;
            }
            (state.step.clone(), grants)
        };
        for (index, first, count, sequence) in grants {
            let (sampler, period) = &self.observers[index];
            let window = Window {
                start: timestamp(first),
                period: prost_types::Duration {
                    seconds: period / 1_000_000_000,
                    nanos: (period % 1_000_000_000) as i32,
                },
                count,
                sequence,
            };
            let answers = sampler.sample.rows(&self.invocation(1), &window).await?;
            let mut state = self.state.lock().map_err(|_| poisoned())?;
            for answer in answers {
                // A Template May Capture Only Some of the Streams Its Observer Feeds.
                let stream = &sampler.streams[answer.stream].identifier;
                if !self.execution.test_case.get().is_some_and(|case| case.streams.contains(stream)) {
                    continue;
                }
                state.samples.push(Sampled {
                    stream: stream.clone(),
                    step: step.clone(),
                    payload: answer.row,
                    at_ns: first.saturating_add((answer.offset as i64).saturating_mul(*period)),
                });
            }
        }
        Ok(())
    }

    async fn dispatch(&self, operation: &'static str, request: Vec<u8>) -> Result<Vec<u8>> {
        if !self.requirements.contains(&operation) {
            return Err(Error::Invalid(format!("Undeclared Requirement: {operation}")));
        }
        match operation {
            "harmos.plugin.v1.Time/Get" => {
                TimeGetRequest::decode(request.as_slice()).map_err(decode)?;
                let now = self.state.lock().map_err(|_| poisoned())?.now_ns;
                Ok(TimeGetResponse { now: Some(timestamp(now)) }.encode_to_vec())
            }
            "harmos.plugin.v1.Time/Sleep" => {
                let request = TimeSleepRequest::decode(request.as_slice()).map_err(decode)?;
                self.advance(request.duration.map_or(0, duration_ns)).await?;
                Ok(TimeSleepResponse {}.encode_to_vec())
            }
            "dokime.host.v1.Backend/Environment" => {
                BackendEnvironmentRequest::decode(request.as_slice()).map_err(decode)?;
                let in_step = !self.state.lock().map_err(|_| poisoned())?.step.is_empty();
                Ok(BackendEnvironmentResponse {
                    backend_pid: process::id(),
                    in_step,
                    resolved_at: None,
                }
                .encode_to_vec())
            }
            "dokime.host.v1.evidence.Records/Append" => {
                let request = RecordsAppendRequest::decode(request.as_slice()).map_err(decode)?;
                scoped(&request.execution)?;
                let mut state = self.state.lock().map_err(|_| poisoned())?;
                let at_ns = request.source_at.as_ref().map_or(state.now_ns, timestamp_ns);
                let step = state.step.clone();
                state.records.push(Recorded {
                    step,
                    kind: request.kind,
                    payload: request.payload,
                    at_ns,
                });
                Ok(RecordsAppendResponse {
                    ordinal: state.records.len() as u64,
                    receipt: None,
                }
                .encode_to_vec())
            }
            "dokime.host.v1.evidence.Samples/Append" => {
                let request = SamplesAppendRequest::decode(request.as_slice()).map_err(decode)?;
                scoped(&request.execution)?;
                let start_at = Some(timestamp(self.sample(request)?));
                Ok(SamplesAppendResponse { start_at }.encode_to_vec())
            }
            "dokime.host.v1.evidence.Samples/Count" => {
                let request = SamplesCountRequest::decode(request.as_slice()).map_err(decode)?;
                scoped(&request.execution)?;
                let count = self.statistics(&request.stream, "", &request.step)?.count;
                Ok(SamplesCountResponse { count }.encode_to_vec())
            }
            "dokime.host.v1.evidence.Records/List" => {
                let request = RecordsListRequest::decode(request.as_slice()).map_err(decode)?;
                let step = request.selection.and_then(|selection| selection.scope).and_then(|scope| scope.step_id);
                let state = self.state.lock().map_err(|_| poisoned())?;
                let matching = state
                    .records
                    .iter()
                    .enumerate()
                    .filter(|(_, record)| record.kind == request.record_type && step.as_ref().is_none_or(|step| step == &record.step))
                    .map(|(index, record)| CapturedRecord {
                        payload: record.payload.clone(),
                        record_id: (index + 1).to_string(),
                        sequence: index as u64 + 1,
                        timestamp: Some(timestamp(record.at_ns)),
                        record_type: record.kind.clone(),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                let limit = request.page.as_ref().map_or(0, |page| page.page_size as usize);
                let limit = if limit == 0 { matching.len() } else { limit };
                Ok(RecordsListResponse {
                    count: matching.len() as u64,
                    last: matching.last().cloned(),
                    records: matching.into_iter().take(limit).collect(),
                    resolved_at: Some(Default::default()),
                    ..Default::default()
                }
                .encode_to_vec())
            }
            "dokime.host.v1.evidence.Logs/Append" => {
                let request = LogsAppendRequest::decode(request.as_slice()).map_err(decode)?;
                scoped(&request.execution)?;
                let mut state = self.state.lock().map_err(|_| poisoned())?;
                let step = state.step.clone();
                state.logs.push(Logged {
                    step,
                    severity: Severity::try_from(request.severity).unwrap_or_default(),
                    message: request.message,
                });
                Ok(LogsAppendResponse { receipt: None }.encode_to_vec())
            }
            "dokime.host.v1.Prompts/Create" => {
                let request = PromptsCreateRequest::decode(request.as_slice()).map_err(decode)?;
                let definition = request.definition.unwrap_or_default();
                let reply = self.answers.get(&request.prompt).cloned();
                let reply = reply.unwrap_or_else(|| match definition.choices.first() {
                    Some(choice) => Reply::Choose(choice.clone()),
                    None => Reply::Submit(HashMap::new()),
                });
                let cancelled = matches!(reply, Reply::Cancel);
                let (choice, given) = match reply {
                    Reply::Choose(choice) => (choice, HashMap::new()),
                    Reply::Submit(given) => (String::new(), given),
                    Reply::Cancel => Default::default(),
                };
                let mut values = HashMap::new();
                if !cancelled {
                    if choice.is_empty() != definition.choices.is_empty() || !choice.is_empty() && !definition.choices.contains(&choice) {
                        return Err(Error::Invalid(format!("Testing Host: Answer Prompt {} With One of Its Choices", request.prompt)));
                    }
                    for field in &definition.fields {
                        let metadata = field.metadata.as_ref().expect("Prompt Field Metadata");
                        let opened = match field.expression.as_ref().and_then(|expression| expression.kind.as_ref()) {
                            Some(parameter_expression::Kind::Literal(value)) => Some(value),
                            _ => None,
                        };
                        let value = given.get(&metadata.identifier).or(opened);
                        let value = value.filter(|value| !matches!(value.kind, None | Some(value::Kind::Null(_))));
                        if let Some(value) = value {
                            values.insert(metadata.identifier.clone(), value.clone());
                        } else if field.required {
                            let label = &metadata.label;
                            return Err(Error::Invalid(format!(
                                "Testing Host: Answer {label} of Prompt {} With Harness::answers",
                                request.prompt
                            )));
                        }
                    }
                }
                let mut state = self.state.lock().map_err(|_| poisoned())?;
                let step = state.step.clone();
                state.prompts.push(Prompted {
                    step,
                    prompt: request.prompt.clone(),
                    choice: choice.clone(),
                    cancelled,
                });
                Ok(PromptsCreateResponse {
                    prompt: request.prompt,
                    choice,
                    values,
                    responder: RESPONDER.into(),
                    submitted_at: Some(timestamp(state.now_ns)),
                    accepted: !cancelled,
                }
                .encode_to_vec())
            }
            "dokime.host.v1.executions.Progress/Get" => {
                ProgressGetRequest::decode(request.as_slice()).map_err(decode)?;
                let state = self.state.lock().map_err(|_| poisoned())?;
                Ok(ProgressGetResponse {
                    value: state.progress.clone(),
                    revision: state.revision.to_be_bytes().to_vec(),
                    resolved_at: None,
                }
                .encode_to_vec())
            }
            "dokime.host.v1.executions.Progress/Set" => {
                let request = ProgressSetRequest::decode(request.as_slice()).map_err(decode)?;
                let mut state = self.state.lock().map_err(|_| poisoned())?;
                if request.expected_revision != state.revision.to_be_bytes() {
                    return Err(Error::failure(
                        Classification::Refused,
                        "revision_conflict",
                        "Set Progress: The Revision Changed",
                        "Read the Current Progress and Retry",
                    ));
                }
                state.revision += 1;
                state.progress = request.value;
                Ok(ProgressSetResponse {
                    value: state.progress.clone(),
                    revision: state.revision.to_be_bytes().to_vec(),
                    receipt: None,
                }
                .encode_to_vec())
            }
            "dokime.host.v1.Evidence/Statistics" => {
                let request = EvidenceStatisticsRequest::decode(request.as_slice()).map_err(decode)?;
                let statistics = self.statistics(&request.stream, &request.field, &request.step)?;
                Ok(EvidenceStatisticsResponse {
                    statistics: Some(statistics),
                    resolved_at: None,
                }
                .encode_to_vec())
            }
            _ => Err(Error::failure(
                Classification::Refused,
                "testing_host_unsupported",
                format!("Testing Host: {operation} Is Not Simulated"),
                "Exercise This Operation Against a Real Host",
            )),
        }
    }

    // Keep a Step's Samples as One Encoded Row Each, Placed and Refused as a Host Would.
    fn sample(&self, request: SamplesAppendRequest) -> Result<i64> {
        let refused = |action: String| Error::Invalid(format!("Sample Stream {}: {action}", request.stream));
        let stream = self.written.get(&request.stream);
        let stream = stream.ok_or_else(|| refused("Leave It Without an Observer, So Steps Can Write It".into()))?;
        let mut state = self.state.lock().map_err(|_| poisoned())?;
        if state.step.is_empty() {
            return Err(refused("Call It From a Step".into()));
        }
        if request.interval_ns == 0 && request.remaining > 1 {
            return Err(refused("Give the interval Between Rows".into()));
        }
        let interval_ns = request.interval_ns as i64;
        let last_ns = state.samples.iter().rev().find(|sample| sample.stream == request.stream).map(|sample| sample.at_ns);
        let ending_now = state.now_ns - (request.remaining as i64 - 1) * interval_ns;
        let start_ns = match &request.start_at {
            Some(start) => timestamp_ns(start),
            None => last_ns.map_or(ending_now, |last_ns| ending_now.max(last_ns + interval_ns)),
        };
        if let Some(last_ns) = last_ns.filter(|last_ns| start_ns < *last_ns) {
            return Err(refused(format!("Start at or After Its Last Sample, at {}, Not at {}", timestamp(last_ns), timestamp(start_ns))));
        }
        let layout = columns::layout(stream.types.clone(), &stream.message).map_err(Error::Invalid)?;
        let row = layout.parent_pool().get_message_by_name(&stream.message);
        let row = row.ok_or_else(|| Error::Invalid(format!("Missing Descriptor {}", stream.message)))?;
        let columns = DynamicMessage::decode(layout, request.columns.as_slice()).map_err(decode)?;
        let step = state.step.clone();
        for index in 0..request.count as usize {
            let mut message = DynamicMessage::new(row.clone());
            for field in row.fields() {
                let column = columns.get_field_by_name(field.name());
                match column.as_deref().and_then(|column| column.as_list()).and_then(|column| column.get(index)) {
                    // An Optional Field's Column Holds One Message per Row, Empty Where the Row Leaves It Out.
                    Some(prost_reflect::Value::Message(element)) if field.field_descriptor_proto().proto3_optional() => {
                        if element.has_field_by_name("value")
                            && let Some(value) = element.get_field_by_name("value")
                        {
                            message.set_field(&field, value.into_owned());
                        }
                    }
                    Some(value) => message.set_field(&field, value.clone()),
                    None => return Err(refused(format!("Give Every Row Its {}", field.name()))),
                }
            }
            state.samples.push(Sampled {
                stream: request.stream.clone(),
                step: step.clone(),
                payload: message.encode_to_vec(),
                at_ns: start_ns + index as i64 * interval_ns,
            });
        }
        Ok(start_ns)
    }

    // One Numeric Field Summarized as a Host Would.
    fn statistics(&self, stream: &str, field: &str, step: &str) -> Result<Statistics> {
        let state = self.state.lock().map_err(|_| poisoned())?;
        let samples =
            state.samples.iter().filter(|sample| sample.stream == stream && (step.is_empty() || sample.step == step)).collect::<Vec<_>>();
        let mut statistics = Statistics {
            count: samples.len() as u64,
            ..Default::default()
        };
        if field.is_empty() || samples.is_empty() {
            return Ok(statistics);
        }
        let observed = self.observers.iter().flat_map(|(sampler, _)| &sampler.streams).find(|declared| declared.identifier == stream);
        let declared = observed.or_else(|| self.written.get(stream));
        let declared =
            declared.ok_or_else(|| Error::Invalid(format!("Testing Host: Observe Stream {stream} Before Reading Its Statistics")))?;
        let pool = DescriptorPool::from_file_descriptor_set(declared.types.clone()).map_err(|error| Error::Invalid(error.to_string()))?;
        let descriptor = pool
            .get_message_by_name(&declared.message)
            .ok_or_else(|| Error::Invalid(format!("Missing Descriptor {}", declared.message)))?;
        let member = descriptor.get_field_by_name(field).ok_or_else(|| Error::Invalid(format!("Statistics: Unknown Field {field}")))?;
        let mut values = Vec::new();
        for sample in samples {
            let message = DynamicMessage::decode(descriptor.clone(), sample.payload.as_slice()).map_err(decode)?;
            let value = message.get_field(&member);
            values.push(numeric(value.as_ref()).ok_or_else(|| Error::Invalid(format!("Statistics: Field {field} Is Not Numeric")))?);
        }
        let sum = values.iter().map(|(number, _)| number).sum::<f64>();
        let number = |number: f64| Value { kind: Some(value::Kind::Number(number)) };
        statistics.min = values.iter().min_by(|left, right| left.0.total_cmp(&right.0)).map(|(_, value)| value.clone());
        statistics.max = values.iter().max_by(|left, right| left.0.total_cmp(&right.0)).map(|(_, value)| value.clone());
        statistics.first = values.first().map(|(_, value)| value.clone());
        statistics.last = values.last().map(|(_, value)| value.clone());
        let whole = |value: &Value| match value.kind {
            Some(value::Kind::Integer(number)) => Some(i128::from(number)),
            Some(value::Kind::UnsignedInteger(number)) => Some(i128::from(number)),
            _ => None,
        };
        statistics.sum = Some(match values.iter().map(|(_, value)| whole(value)).sum::<Option<i128>>() {
            Some(total) => exact(total),
            None => number(sum),
        });
        let mean = sum / values.len() as f64;
        statistics.mean = Some(number(mean));
        statistics.stddev = (values.iter().map(|(value, _)| (value - mean).powi(2)).sum::<f64>() / values.len() as f64).sqrt();
        let mut ranked = values.iter().map(|(number, _)| *number).collect::<Vec<_>>();
        ranked.sort_by(f64::total_cmp);
        let rank = |fraction: f64| {
            let at = fraction * (ranked.len() - 1) as f64;
            let (low, high) = (ranked[at.floor() as usize], ranked[at.ceil() as usize]);
            Some(number(low + (high - low) * at.fract()))
        };
        (statistics.median, statistics.p05, statistics.p95, statistics.p99) = (rank(0.5), rank(0.05), rank(0.95), rank(0.99));
        Ok(statistics)
    }
}

impl LocalHost for Memory {
    fn call<'a>(&'a self, operation: &'static str, request: Vec<u8>) -> FutureResult<'a, Vec<u8>> {
        Box::pin(self.dispatch(operation, request))
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn literal(expression: Option<crate::ParameterExpression>) -> Option<Value> {
    match expression?.kind? {
        crate::parameter_expression::Kind::Literal(value) => Some(value),
        _ => None,
    }
}

/// Whether a Declaration's Local Name or a Full Name Selects a Stored One.
fn selects(selector: &str, stored: &str) -> bool {
    stored == selector || stored.strip_suffix(selector).is_some_and(|parent| parent.ends_with('.'))
}

fn scoped(execution: &str) -> Result<()> {
    if execution != EXECUTION {
        return Err(Error::Invalid(format!("Testing Host: Select the Calling Execution, Not {execution}")));
    }
    Ok(())
}

fn exact(total: i128) -> Value {
    let kind = value::Kind::Exact(ExactNumber {
        negative: total < 0,
        numerator: total.unsigned_abs().to_string(),
        denominator: "1".into(),
    });
    Value { kind: Some(kind) }
}

/// A Number for the Arithmetic Beside the Value as Its Field Holds It.
fn numeric(value: &prost_reflect::Value) -> Option<(f64, Value)> {
    let (number, kind) = match value {
        prost_reflect::Value::F64(value) => (*value, value::Kind::Number(*value)),
        prost_reflect::Value::F32(value) => (f64::from(*value), value::Kind::Number(f64::from(*value))),
        prost_reflect::Value::I32(value) => (f64::from(*value), value::Kind::Integer(i64::from(*value))),
        prost_reflect::Value::I64(value) => (*value as f64, value::Kind::Integer(*value)),
        prost_reflect::Value::U32(value) => (f64::from(*value), value::Kind::UnsignedInteger(u64::from(*value))),
        prost_reflect::Value::U64(value) => (*value as f64, value::Kind::UnsignedInteger(*value)),
        _ => return None,
    };
    Some((number, Value { kind: Some(kind) }))
}

fn duration_ns(duration: prost_types::Duration) -> i64 {
    duration.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(duration.nanos))
}

fn decode(error: impl fmt::Display) -> Error {
    Error::Invalid(format!("Testing Host: {error}"))
}

fn poisoned() -> Error {
    Error::Invalid("Testing Host State Poisoned".into())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::Harness;
    use crate::templates::{Context, Handler, Step, Template};
    use crate::{Classification, Error, Plugin, Result, Suite, Termination};

    #[tokio::test]
    async fn failed_and_cancelled_initialization_clean_up_partial_state_once() -> Result<()> {
        for cancelled in [false, true] {
            let observed = Arc::new(Mutex::new(Vec::new()));
            let cleanup_observed = observed.clone();
            let template = Template {
                identifier: "partial".into(),
                initialize: Some(Handler::new(async move |context: &Context| {
                    context.set(37_u32);
                    if cancelled {
                        return Err(Error::failure(Classification::Cancelled, "cancelled", "Stopped by the Plugin", "Run Again"));
                    }
                    Err(Error::Invalid("Initialize: Connect the Device".into()))
                })),
                steps: vec![Step {
                    identifier: "unreachable".into(),
                    ..Step::new("Unreachable", async |_: &Context| panic!("A Failed Initialization Cannot Run Steps"))
                }],
                cleanup: Some(Handler::new(async move |context: &Context| {
                    cleanup_observed.lock().unwrap().push((*context.get::<u32>()?, context.termination()));
                    Ok(())
                })),
                ..Template::of::<()>()
            };
            let plugin = Plugin {
                identifier: "fixture".into(),
                suites: vec![Suite {
                    identifier: "fixture.fixture".into(),
                    templates: vec![template],
                    ..Suite::of::<()>()
                }],
                ..Plugin::of::<()>("1.0.0")
            };
            let report = Harness::new(plugin, "fixture.fixture.partial").run().await?;
            let termination = if cancelled { Termination::Stopped } else { Termination::Failed };
            assert_eq!(report.termination(), termination);
            if cancelled {
                assert!(matches!(report.failure(), Some(Error::Failure(f)) if f.message == "Stopped by the Plugin"));
            }
            assert_eq!(*observed.lock().unwrap(), [(37, Some(termination))]);
        }
        Ok(())
    }
}
