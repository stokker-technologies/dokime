/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Context

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    any::{self, Any, TypeId},
    collections::{HashMap, HashSet},
    future,
    io::Cursor,
    mem,
    num::NonZeroUsize,
    ops::Deref,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

// Third Party Imports
use ::harmos::{OperationInput, plugin};
use harmos_protocol::host::{TimeGetRequest, TimeSleepRequest};
use prost_reflect::ReflectMessage;
use prost_types::Timestamp;

// Local Imports
use crate::client::{mutations, queries::Paging};
use crate::fields::{FieldExpression, FieldStatistics, Numeric};
use crate::operation::FutureResult;
use crate::operations::{Secret, SettingType};
use crate::plugin::{
    HostContentArtifactsCreateOptions, HostDocumentsAppendPartsOptions, HostEvidenceNotesCreateOptions, HostEvidenceTraceabilityGetOptions,
    HostEvidenceTraceabilitySetOptions, HostExecutionsProgressSetOptions, HostPromptsCreateOptions, Question, StepSelector,
};
use crate::resource;
use crate::template::{Names, Procedure, SelectedStep};
use crate::templates::{DocumentPart, Environment, PromptAnswer, RecordRow, SampleTimes, TraceabilitySetOptions};
use crate::wire::host::EvidenceStatisticsRequest;
use crate::wire::host::evidence::{
    CapturedRecordSelection, LogsAppendRequest, RecordsAppendRequest, RecordsListRequest, SamplesAppendRequest, SamplesCountRequest,
};
use crate::{AnnotationOwner, NoteWritable, OperatorNote, PromptAction};
use crate::{
    ArtifactMetadata,
    transfers::{self, Uploads},
};
use crate::{
    Classification, FieldReference,
    authoring::build_identifier,
    data_expression, payload,
    rows::{Named, Record, Stream},
};
use crate::{Error, Parameters, Result, requests, requests::Wire};
use crate::{
    EvidenceScope, ExecutionProgressValue, Metadata, OperationPolicy, PageRequest, RecordsListResponse, Severity, TraceabilityEntry, Value,
};
use crate::{Origin, Termination, TestCase, origin};

/* === Constants === */

const PART_BYTES: usize = 1024 * 1024;

tokio::task_local! {
    // The Running Template Handler, So a Capture Started by an Earlier Step Stops Through a Later One.
    static HANDLER: Context;
}

/* === Macros === */

/* === Type Aliases === */

type Resources = Mutex<HashMap<TypeId, Arc<dyn Any + Send + Sync>>>;

/* === Structs === */

#[derive(Clone)]
pub(crate) struct Executions {
    store: Arc<Mutex<HashMap<String, Arc<Execution>>>>,
    state: Arc<dyn Any + Send + Sync>,
    pub(crate) resources: Arc<resource::Resources>,
    pub(crate) names: Arc<Names>,
    secrets: Arc<HashSet<String>>,
}

// One operation's host channel and the resources shared by its execution.
#[derive(Clone)]
pub struct Context {
    transport: Transport,
    execution: Arc<Execution>,
    termination: Option<Termination>,
    state: Arc<dyn Any + Send + Sync>,
    pub(crate) resources: Arc<resource::Resources>,
    pub(crate) names: Arc<Names>,
    secrets: Arc<HashSet<String>>,
}

// An In-Process Host Answering Encoded Requests by Operation Identity.
pub(crate) struct Local {
    pub host: Arc<dyn LocalHost>,
    pub scope: String,
    pub attempt: u32,
}

#[derive(Default)]
pub(crate) struct Execution {
    pub test_case: OnceLock<TestCase>,
    pub origin: OnceLock<Origin>,
    pub procedure: OnceLock<Arc<Procedure>>,
    resources: Resources,
}

// Drop Also Runs When Cleanup Is Cancelled or Fails.
pub(crate) struct EndExecution {
    executions: Executions,
    scope: String,
    execution: Arc<Execution>,
}

pub(crate) struct Watching<T: ReflectMessage + Default + 'static> {
    incoming: plugin::Watching<Wire<T>>,
}
impl<T: ReflectMessage + Default + 'static> Watching<T> {
    pub(crate) async fn next(&mut self) -> Result<Option<T>> {
        Ok(self.incoming.next().await?.map(|value| value.0))
    }
}

/// A Typed Record Selection Within the Current Template.
pub struct RecordsQuery<'a, T: Record> {
    context: &'a Context,
    record: Named<T>,
    step: Option<SelectedStep>,
}

/// A Stream Field Summary Within the Current Template.
pub struct StatisticsQuery<'a, T: Numeric> {
    context: &'a Context,
    field: FieldExpression<T>,
    step: Option<SelectedStep>,
}

/// The Samples This Execution Has Saved of One Stream.
pub struct SamplesSelection<'a> {
    context: &'a Context,
    stream: String,
    step: Option<SelectedStep>,
}

/// A Pending Operation Call; Await It to Invoke the Operation.
pub struct OperationCall<'a, Q> {
    context: &'a Context,
    request: Q,
    policy: Option<OperationPolicy>,
}

/* === Enums === */

#[derive(Clone)]
enum Transport {
    Harmos(Box<plugin::Context>),
    Local(Arc<Local>),
}

/* === Traits === */

pub(crate) trait LocalHost: Send + Sync {
    fn call<'a>(&'a self, operation: &'static str, request: Vec<u8>) -> FutureResult<'a, Vec<u8>>;
}

/* === Implementations === */

impl Executions {
    pub(crate) fn new(state: Arc<dyn Any + Send + Sync>, secrets: HashSet<String>) -> Self {
        Self {
            store: Arc::new(Mutex::new(HashMap::new())),
            state,
            resources: Arc::new(resource::Resources::default()),
            names: Arc::default(),
            secrets: Arc::new(secrets),
        }
    }
}
impl Deref for Executions {
    type Target = Mutex<HashMap<String, Arc<Execution>>>;
    fn deref(&self) -> &Self::Target {
        &self.store
    }
}

impl Execution {
    pub(crate) fn new(test_case: TestCase, origin: Origin) -> Arc<Self> {
        Arc::new(Self {
            test_case: OnceLock::from(test_case),
            origin: OnceLock::from(origin),
            ..Default::default()
        })
    }
    pub(crate) fn clear(&self) -> Result<()> {
        let retired = mem::take(&mut *self.resources.lock().map_err(|_| Error::Invalid("Execution Resource Store Poisoned".into()))?);
        drop(retired);
        Ok(())
    }
}

impl Context {
    pub(crate) fn execution(
        transport: &plugin::Context, executions: &Executions, identifier: &str, test_case: Option<TestCase>, origin: Option<Origin>,
        procedure: &Arc<Procedure>,
    ) -> Result<Self> {
        if identifier.is_empty() || transport.scope()? != identifier {
            return Err(Error::Invalid("Execution Must Match the Inherited Harmos Scope".into()));
        }
        let test_case = test_case.ok_or_else(|| Error::Invalid("Execution Call Requires Its Test Case".into()))?;
        let origin = origin.ok_or_else(|| Error::Invalid("Execution Call Requires Its Origin".into()))?;
        let Some(origin::Kind::PluginRun(run)) = origin.kind.as_ref() else {
            return Err(Error::Invalid("Plugin Operations Require a PluginRun Origin".into()));
        };
        if run.template != procedure.template || run.plugin.is_empty() || run.test_case.as_ref() != Some(&test_case) {
            return Err(Error::Invalid("Execution Origin Requires an Entry and Matching Template and Test Case".into()));
        }
        let state = executions.state.clone();
        let secrets = executions.secrets.clone();
        let resources = executions.resources.clone();
        let names = executions.names.clone();
        let mut executions = executions.lock().map_err(|_| Error::Invalid("Execution Store Poisoned".into()))?;
        let execution = executions.entry(identifier.into()).or_default();
        if execution.test_case.get().is_some_and(|existing| existing != &test_case)
            || execution.origin.get().is_some_and(|existing| existing != &origin)
        {
            return Err(Error::Invalid("Execution Definition Changed Between Calls".into()));
        }
        execution.test_case.get_or_init(|| test_case);
        execution.origin.get_or_init(|| origin);
        execution.procedure.get_or_init(|| procedure.clone());
        Ok(Self {
            transport: Transport::Harmos(Box::new(transport.clone())),
            execution: execution.clone(),
            termination: None,
            state,
            resources,
            names,
            secrets,
        })
    }

    pub(crate) fn invocation(transport: &plugin::Context, executions: &Executions) -> Result<Self> {
        let state = executions.state.clone();
        let secrets = executions.secrets.clone();
        let resources = executions.resources.clone();
        let names = executions.names.clone();
        let executions = executions.lock().map_err(|_| Error::Invalid("Execution Store Poisoned".into()))?;
        let execution = executions.get(transport.scope().unwrap_or_default()).cloned().unwrap_or_default();
        Ok(Self {
            transport: Transport::Harmos(Box::new(transport.clone())),
            execution,
            termination: None,
            state,
            resources,
            names,
            secrets,
        })
    }

    pub(crate) fn publication(transport: &plugin::Context, executions: &Executions) -> Result<Self> {
        let state = executions.state.clone();
        let secrets = executions.secrets.clone();
        let resources = executions.resources.clone();
        let names = executions.names.clone();
        let mut executions = executions.lock().map_err(|_| Error::Invalid("Execution Store Poisoned".into()))?;
        if transport.scope().is_err() {
            executions.entry(String::new()).or_default();
        }
        let execution = executions.get(transport.scope().unwrap_or_default()).ok_or_else(|| {
            Error::Invalid(format!("Start Execution {} Before Requesting Its Samples", transport.scope().unwrap_or_default()))
        })?;
        Ok(Self {
            transport: Transport::Harmos(Box::new(transport.clone())),
            execution: execution.clone(),
            termination: None,
            state,
            resources,
            names,
            secrets,
        })
    }

    pub(crate) fn local(local: Local, execution: Arc<Execution>, state: Arc<dyn Any + Send + Sync>) -> Self {
        Self {
            transport: Transport::Local(Arc::new(local)),
            execution,
            termination: None,
            state,
            resources: Arc::new(resource::Resources::default()),
            names: Arc::default(),
            secrets: Arc::new(HashSet::new()),
        }
    }

    pub fn plugin<T: Send + Sync + 'static>(&self) -> Result<&T> {
        self.state
            .downcast_ref()
            .ok_or_else(|| Error::Invalid(format!("Read Plugin State: Supply {} With Plugin::state", any::type_name::<T>())))
    }
    pub fn state(&self) -> Result<plugin::StateHandle> {
        match &self.transport {
            Transport::Harmos(transport) => Ok(transport.state()),
            Transport::Local(_) => Err(Error::Invalid("Access Durable Plugin State: Register the Plugin With a Product Host".into())),
        }
    }
    /// Read one of the plugin's declared secrets, as in `ctx.secret(&TOKEN)`.
    pub async fn secret(&self, secret: &Secret) -> Result<Vec<u8>> {
        let identifier = self.declared("Read", secret)?;
        Ok(self.host().secrets.get(identifier).await?.secret)
    }
    /// Save one of the plugin's declared secrets, such as a token a sign-in returned.
    pub async fn save_secret(&self, secret: &Secret, value: &str) -> Result<()> {
        let identifier = self.declared("Save", secret)?;
        let value = crate::wire::host::SecretWritable {
            metadata: Some(crate::Metadata {
                identifier: identifier.clone(),
                ..Default::default()
            }),
            value: Some(value.into()),
        };
        self.host().secrets.set(identifier, value, Vec::new()).await.map(|_| ())
    }
    /// Remove one of the plugin's declared secrets, such as on sign-out.
    pub async fn delete_secret(&self, secret: &Secret) -> Result<()> {
        let identifier = self.declared("Delete", secret)?;
        self.host().secrets.delete(vec![identifier], Vec::new()).await.map(|_| ())
    }
    fn declared(&self, action: &str, secret: &Secret) -> Result<String> {
        if !self.secrets.contains(secret.identifier) {
            return Err(Error::Invalid(format!("{action} Secret {}: List It in the Plugin's secrets", secret.label)));
        }
        Ok(secret.identifier.into())
    }
    pub fn execution_id(&self) -> &str {
        match &self.transport {
            Transport::Harmos(transport) => transport.scope().unwrap_or_default(),
            Transport::Local(local) => &local.scope,
        }
    }
    pub fn termination(&self) -> Option<Termination> {
        self.termination
    }
    pub(crate) fn with_termination(mut self, termination: i32) -> Result<Self> {
        self.termination = Some(Termination::try_from(termination).map_err(|_| Error::Invalid("Invalid Cleanup Termination".into()))?);
        Ok(self)
    }
    pub fn attempt(&self) -> u32 {
        match &self.transport {
            Transport::Harmos(transport) => transport.attempt,
            Transport::Local(local) => local.attempt,
        }
    }
    pub fn test_case(&self) -> Result<&TestCase> {
        self.execution.test_case.get().ok_or_else(|| Error::Invalid("This Call Has No Test Case".into()))
    }
    pub fn origin(&self) -> Result<&Origin> {
        self.execution.origin.get().ok_or_else(|| Error::Invalid("This Call Has No Execution Origin".into()))
    }

    // Replace a resource of this type. Interior mutation belongs to the resource itself.
    pub fn set<T: Send + Sync + 'static>(&self, value: T) {
        let replaced =
            self.execution.resources.lock().expect("Execution Resource Store Poisoned").insert(TypeId::of::<T>(), Arc::new(value));
        drop(replaced);
    }

    pub fn get<T: Send + Sync + 'static>(&self) -> Result<Arc<T>> {
        self.execution
            .resources
            .lock()
            .map_err(|_| Error::Invalid("Execution Resource Store Poisoned".into()))?
            .get(&TypeId::of::<T>())
            .cloned()
            .and_then(|resource| resource.downcast().ok())
            .ok_or_else(|| Error::Invalid(format!("Missing Resource: {}", any::type_name::<T>())))
    }

    /// This case's parameters, as in `ctx.parameters::<SweepParameters>()?`.
    pub fn parameters<T: Parameters>(&self) -> Result<T> {
        T::read(&self.test_case()?.parameters)
    }

    pub(crate) async fn operation_with<Q: requests::Request>(&self, request: Q, policy: Option<OperationPolicy>) -> Result<Q::Response> {
        match &self.transport {
            Transport::Harmos(transport) => Ok(transport.operation_with(Wire(request), policy.map(Into::into)).await?.0),
            Transport::Local(local) => {
                let reply = local.host.call(Q::ID, prost::Message::encode_to_vec(&request)).await?;
                <Q::Response as prost::Message>::decode(reply.as_slice()).map_err(|error| Error::Invalid(format!("{}: {error}", Q::ID)))
            }
        }
    }
    /// Invoke an Operation; Await It Directly or Set a Per-Call `.policy(...)` First.
    pub fn operation<Q: OperationInput>(&self, request: Q) -> OperationCall<'_, Q> {
        OperationCall { context: self, request, policy: None }
    }
    async fn call<Q: OperationInput>(&self, request: Q, policy: Option<OperationPolicy>) -> Result<Q::Response> {
        match &self.transport {
            Transport::Harmos(transport) => Ok(transport.operation_with(request, policy.map(Into::into)).await?),
            Transport::Local(_) => Err(Error::failure(
                ::harmos::Classification::Refused,
                "testing_host_unsupported",
                "Testing Host: Operation Invocation Is Not Simulated",
                "Exercise This Operation Against a Real Host",
            )),
        }
    }
    pub(crate) async fn watch<Q: requests::Request>(&self, request: Q, max_item_bytes: NonZeroUsize) -> Result<Watching<Q::Response>> {
        match &self.transport {
            Transport::Harmos(transport) => Ok(Watching {
                incoming: transport.watch(Wire(request), max_item_bytes).await?,
            }),
            Transport::Local(_) => Err(Error::failure(
                ::harmos::Classification::Refused,
                "testing_host_unsupported",
                format!("Testing Host: {} Is Not Simulated", Q::ID),
                "Exercise This Operation Against a Real Host",
            )),
        }
    }

    pub async fn sleep(&self, duration: Duration) -> Result<()> {
        match &self.transport {
            Transport::Harmos(transport) => transport.sleep(duration).await,
            Transport::Local(_) => {
                let duration = duration.try_into().map_err(|error| Error::Invalid(format!("Sleep: Invalid Duration: {error}")))?;
                self.operation_with(TimeSleepRequest { duration: Some(duration) }, None).await?;
                Ok(())
            }
        }
    }
    pub async fn now(&self) -> Result<Timestamp> {
        match &self.transport {
            Transport::Harmos(transport) => transport.now().await,
            Transport::Local(_) => self
                .operation_with(TimeGetRequest {}, None)
                .await?
                .now
                .ok_or_else(|| Error::Invalid("Get Host Time: Supply the Current Time".into())),
        }
    }
    pub async fn cancelled(&self) -> String {
        match &self.transport {
            Transport::Harmos(transport) => transport.cancelled().await,
            // The In-Process Host Never Cancels a Running Invocation.
            Transport::Local(_) => future::pending().await,
        }
    }

    /// Read One Setting as the Type Its Declaration Gives, Such as the Duration an Observer's `interval_setting` Names.
    pub async fn setting<T: SettingType>(&self, name: &str) -> Result<T> {
        let response = self.host().plugins.settings.list().await?;
        let value = response
            .value
            .and_then(|mut settings| settings.values.remove(name))
            .and_then(|value| value.value)
            .ok_or_else(|| Error::Invalid(format!("Read Setting {name}: Declare and Configure It")))?;
        T::from_setting(value).ok_or_else(|| Error::Invalid(format!("Read Setting {name}: Save the Declared Type in the Plugin Settings")))
    }

    pub async fn prompt_answer(&self, prompt: impl Into<Question>, values: HashMap<String, Value>) -> Result<PromptAnswer> {
        let prompt = prompt.into();
        let mut definition = prompt.definition;
        let metadata = definition.metadata.as_mut().expect("Prompt Metadata");
        metadata.identifier = self.resolve(&metadata.identifier)?;
        let identifier = metadata.identifier.clone();
        let answer = self
            .host()
            .prompts
            .create_with(
                identifier.clone(),
                if prompt.declared { identifier } else { String::new() },
                values,
                HostPromptsCreateOptions {
                    definition: if prompt.declared { None } else { Some(definition) },
                    ..Default::default()
                },
            )
            .await?;
        Ok(PromptAnswer {
            accepted: answer.accepted,
            action: answer.action,
            values: answer.values,
        })
    }

    // Records Belong to the Plugin; Steps, Criteria and Prompts Belong to the Template.
    fn resolve_record<T: Record>(&self, record: &Named<T>) -> Result<String> {
        let undeclared = || Error::Invalid(format!("Find Record {}: List It in the records of a Template or Observer", record.label()));
        self.names.records.get(record.identifier()).cloned().ok_or_else(undeclared)
    }

    fn resolve(&self, local: &str) -> Result<String> {
        let Some(origin::Kind::PluginRun(run)) = self.origin()?.kind.as_ref() else {
            return Err(Error::Invalid("Resolve Declaration: Call From a Template Operation".into()));
        };
        if local.is_empty() {
            return Err(Error::Invalid("Resolve Declaration: Supply a Nonempty Local Identifier".into()));
        }
        Ok(build_identifier(&run.template, local, false))
    }

    fn frozen_step(&self, step: &SelectedStep) -> Result<String> {
        let Some(origin::Kind::PluginRun(run)) = self.origin()?.kind.as_ref() else {
            return Err(Error::Invalid("Select Step: Call From a Template Operation".into()));
        };
        step.resolve(self.test_case()?, &run.template, self.execution.procedure.get().map(Arc::as_ref))
    }

    // Streams Belong to the Plugin: Select the One Frozen Case Stream Named by the Identifier.
    fn case_stream(&self, local: &str) -> Result<String> {
        let streams = &self.test_case()?.streams;
        if streams.iter().any(|stream| stream == local) {
            return Ok(local.into());
        }
        let suffix = format!(".{local}");
        let mut streams = streams.iter().filter(|stream| stream.ends_with(&suffix));
        match (streams.next(), streams.next()) {
            (Some(stream), None) => Ok(stream.clone()),
            (Some(_), Some(_)) => Err(Error::Invalid(format!("Select Stream {local}: State Its Qualified Identifier"))),
            (None, _) => Err(Error::Invalid(format!("Select Stream {local}: List It on the Template"))),
        }
    }

    pub async fn prompt(&self, question: impl Into<Question>, choices: &[&str]) -> Result<String> {
        let mut prompt = question.into();
        if choices.iter().collect::<HashSet<_>>().len() != choices.len() {
            return Err(Error::Invalid("Create Prompt: Supply Distinct Operator Choice Labels".into()));
        }
        if !choices.is_empty() {
            prompt.definition.actions.clear();
            for (index, label) in choices.iter().enumerate() {
                prompt.definition.actions.push(PromptAction::new(index.to_string(), *label));
            }
        }
        let mut definition = prompt.definition.clone();
        let metadata = definition.metadata.as_mut().expect("Prompt Metadata");
        metadata.identifier = self.resolve(&metadata.identifier)?;
        let identity = metadata.identifier.clone();
        let options = HostPromptsCreateOptions {
            definition: Some(definition.clone()),
            ..Default::default()
        };
        let answer = self
            .host()
            .prompts
            .create_with(identity.clone(), if prompt.declared { identity } else { String::new() }, HashMap::new(), options)
            .await?;
        if !answer.accepted {
            return Err(Error::Invalid("Create Prompt: Choose an Accepted Operator Answer".into()));
        }
        definition
            .actions
            .iter()
            .find(|action| action.identifier == answer.action)
            .map(|action| action.label.clone())
            .ok_or_else(|| Error::Invalid("Read Prompt Answer: Choose One of the Declared Actions".into()))
    }

    /// Write one record, as in `ctx.record(LoadPoint { load: 1.0, voltage: 11.98 })`.
    pub async fn record<T: Record>(&self, value: T) -> Result<u64> {
        self.record_as(&T::record(), value).await
    }
    /// Write one record of a type declared with `named`.
    pub async fn record_as<T: Record>(&self, record: &Named<T>, value: T) -> Result<u64> {
        let kind = self.resolve_record(record)?;
        self.operation_with(
            RecordsAppendRequest {
                execution: self.execution_id().into(),
                kind,
                payload: prost::Message::encode_to_vec(&value),
                source_at: None,
                request_id: mutations::request_id(None)?,
            },
            None,
        )
        .await
        .map(|reply| reply.ordinal)
    }

    /// Write samples this step already holds to a stream its template lists and nothing else feeds, as in
    /// `ctx.sample(Waveform::stream(), &rows, SampleTimes { interval, ..Default::default() })`.
    ///
    /// A long call is sent in parts; one that is cut short keeps the samples already accepted.
    pub async fn sample<T: Stream>(&self, stream: Named<T>, rows: &[T], times: SampleTimes) -> Result<()> {
        let identifier = self.case_stream(stream.identifier())?;
        let interval_ns = u64::try_from(times.interval.as_nanos())
            .map_err(|_| Error::Invalid(format!("Sample Stream {identifier}: Give a Shorter interval Between Rows")))?;
        let (mut rows, mut size, mut start_at) = (rows, rows.len(), times.start);
        while !rows.is_empty() {
            // A Part Stays Well Within the Host's Message Limit; Rows Above It Halve the Part Until It Fits.
            size = size.min(rows.len());
            let mut columns = Vec::new();
            T::columns(&rows[..size], &mut columns);
            if columns.len() > PART_BYTES && size > 1 {
                size = size.div_ceil(2);
                continue;
            }
            let request = SamplesAppendRequest {
                execution: self.execution_id().into(),
                stream: identifier.clone(),
                start_at,
                interval_ns,
                count: size as u64,
                remaining: rows.len() as u64,
                columns,
                request_id: mutations::request_id(None)?,
            };
            let placed = self.operation_with(request, None).await?.start_at.unwrap_or_default();
            start_at = Some(timestamp(timestamp_ns(&placed) + size as i64 * interval_ns as i64));
            rows = &rows[size..];
        }
        Ok(())
    }

    /// Read back what this execution recorded, as in `ctx.records(LoadPoint::record()).last().await?`.
    pub fn records<T: Record>(&self, record: Named<T>) -> RecordsQuery<'_, T> {
        RecordsQuery { context: self, record, step: None }
    }

    /// Select the samples a stream has saved so far, as in `ctx.samples(Rail::stream()).count().await?`.
    pub fn samples<T: Stream>(&self, stream: Named<T>) -> SamplesSelection<'_> {
        SamplesSelection {
            context: self,
            stream: stream.identifier().into(),
            step: None,
        }
    }

    /// Summarize one stream field over the execution, as in `ctx.statistics(Rail::voltage())`; narrow it to one step
    /// with `.step(..)`.
    pub fn statistics<T: Numeric>(&self, field: FieldExpression<T>) -> StatisticsQuery<'_, T> {
        StatisticsQuery { context: self, field, step: None }
    }

    pub async fn progress(&self, completed: u64, total: u64, label: impl Into<String>) -> Result<()> {
        let current = self.host().executions.progress.get().await?;
        self.host()
            .executions
            .progress
            .set_with(
                ExecutionProgressValue { completed, total, label: label.into() },
                current.revision,
                HostExecutionsProgressSetOptions {
                    request_id: Some(mutations::request_id(None)?),
                    ..Default::default()
                },
            )
            .await?;
        Ok(())
    }
    pub async fn log(&self, severity: Severity, message: impl Into<String>) -> Result<()> {
        self.operation_with(
            LogsAppendRequest {
                execution: self.execution_id().into(),
                severity: severity as i32,
                message: message.into(),
                at: None,
                request_id: mutations::request_id(None)?,
            },
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn artifact(&self, name: &str, data: Vec<u8>, mime: &str) -> Result<ArtifactMetadata> {
        let request_id = mutations::request_id(None)?;
        let length = data.len() as u64;
        let file = transfers::upload(Uploads::Template(self), Cursor::new(data), length, &request_id).await?;
        let reply = self
            .host()
            .content
            .artifacts
            .create_with(
                file,
                name.into(),
                mime.into(),
                HostContentArtifactsCreateOptions {
                    request_id: Some(format!("{request_id}/attach")),
                    ..Default::default()
                },
            )
            .await?;
        reply.artifact.ok_or_else(|| Error::Invalid("Attach Artifact: Return Its Acknowledged Metadata".into()))
    }
    /// Write a Note on the Calling Execution.
    pub async fn note(&self, text: impl Into<String>) -> Result<OperatorNote> {
        let options = HostEvidenceNotesCreateOptions {
            request_id: Some(mutations::request_id(None)?),
            ..Default::default()
        };
        let reply =
            self.host().evidence.notes.create_with(AnnotationOwner::default(), NoteWritable { message: text.into() }, options).await?;
        reply.note.ok_or_else(|| Error::Invalid("Create Note: Return Its Acknowledged Value".into()))
    }
    pub async fn environment(&self) -> Result<Environment> {
        let reply = self.host().backend.environment().await?;
        Ok(Environment {
            backend_pid: reply.backend_pid,
            in_step: reply.in_step,
        })
    }
    pub async fn traceability(
        &self, identifier: impl Into<String>, value: Value, label: impl Into<String>, source: impl Into<String>, unit: impl Into<String>,
    ) -> Result<()> {
        self.traceability_with(
            identifier,
            value,
            TraceabilitySetOptions {
                label: label.into(),
                source: source.into(),
                unit: unit.into(),
                ..Default::default()
            },
        )
        .await
    }
    pub async fn traceability_with(&self, identifier: impl Into<String>, value: Value, options: TraceabilitySetOptions) -> Result<()> {
        let identifier = identifier.into();
        let host = self.host();
        let current = host
            .evidence
            .traceability
            .get_with(HostEvidenceTraceabilityGetOptions {
                entry: Some(identifier.clone()),
                ..Default::default()
            })
            .await?;
        let entry = TraceabilityEntry {
            metadata: Some(Metadata {
                identifier: identifier.clone(),
                label: options.label,
                ..Default::default()
            }),
            value: Some(value),
            source: options.source,
            unit: options.unit,
            section: options.section,
        };
        host.evidence
            .traceability
            .set_with(
                entry,
                current.revision,
                identifier,
                HostEvidenceTraceabilitySetOptions {
                    request_id: Some(mutations::request_id(None)?),
                    ..Default::default()
                },
            )
            .await?;
        Ok(())
    }
    pub async fn document(&self, part: DocumentPart, section: impl Into<String>) -> Result<()> {
        let mut options = HostDocumentsAppendPartsOptions {
            request_id: Some(mutations::request_id(None)?),
            ..Default::default()
        };
        match part {
            DocumentPart::Section(mut value) => {
                self.names.qualify(&mut *value)?;
                options.subsection = Some(*value);
            }
            DocumentPart::Card(mut value) => {
                self.names.qualify(&mut *value)?;
                options.card = Some(*value);
            }
        }
        self.host().documents.append_parts_with(self.execution_id().into(), section.into(), options).await?;
        Ok(())
    }
    pub(crate) fn end(&self, executions: Executions) -> EndExecution {
        EndExecution {
            executions,
            scope: self.execution_id().into(),
            execution: self.execution.clone(),
        }
    }
}

impl<T: Record> RecordsQuery<'_, T> {
    /// Read one step only: `.step(measure)`, or `.step("channel_2")` when several steps run that handler.
    pub fn step<K>(mut self, step: impl StepSelector<K>) -> Self {
        self.step = Some(step.select());
        self
    }

    fn selection(&self) -> Result<CapturedRecordSelection> {
        let step_id = self.step.as_ref().map(|step| self.context.frozen_step(step)).transpose()?;
        Ok(CapturedRecordSelection {
            scope: Some(EvidenceScope { step_id, ..Default::default() }),
            ..Default::default()
        })
    }

    async fn read(&self, limit: u32) -> Result<RecordsListResponse> {
        self.context
            .operation_with(
                RecordsListRequest {
                    record_type: self.context.resolve_record(&self.record)?,
                    selection: Some(self.selection()?),
                    page: Some(PageRequest { page_size: limit, ..Default::default() }),
                    ..Default::default()
                },
                None,
            )
            .await
    }

    pub async fn last(&self) -> Result<T> {
        let record = self.read(1).await?.last.ok_or_else(|| Error::Invalid("Read Record: Capture a Value Before Reading It".into()))?;
        payload::decode(&record.payload)
    }

    pub async fn count(&self) -> Result<u64> {
        Ok(self.read(1).await?.count)
    }

    pub async fn last_or_none(&self) -> Result<Option<T>> {
        self.read(1).await?.last.map(|record| payload::decode(&record.payload)).transpose()
    }

    pub async fn rows(&self) -> Result<Vec<RecordRow<T>>> {
        let selection = self.selection()?;
        let mut paging = Paging::default();
        let mut rows = Vec::new();
        loop {
            let page = self
                .context
                .operation_with(
                    RecordsListRequest {
                        record_type: self.context.resolve_record(&self.record)?,
                        selection: Some(selection.clone()),
                        at: paging.at.clone(),
                        page: Some(PageRequest {
                            page_token: paging.token.clone(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                    None,
                )
                .await?;
            for record in page.records {
                rows.push(RecordRow {
                    identifier: record.record_id,
                    ordinal: record.sequence,
                    timestamp: record.timestamp,
                    value: payload::decode(&record.payload)?,
                });
            }
            if !paging.advance(page.resolved_at, page.next_page_token)? {
                return Ok(rows);
            }
        }
    }

    pub async fn all(&self) -> Result<Vec<T>> {
        Ok(self.rows().await?.into_iter().map(|row| row.value).collect())
    }
}

impl SamplesSelection<'_> {
    /// Read one step only: `.step(measure)`, or `.step("channel_2")` when several steps run that handler.
    pub fn step<K>(mut self, step: impl StepSelector<K>) -> Self {
        self.step = Some(step.select());
        self
    }

    pub async fn count(&self) -> Result<u64> {
        let request = SamplesCountRequest {
            execution: self.context.execution_id().into(),
            stream: self.context.case_stream(&self.stream)?,
            step: self.step.as_ref().map(|step| self.context.frozen_step(step)).transpose()?.unwrap_or_default(),
        };
        Ok(self.context.operation_with(request, None).await?.count)
    }
}

impl<T: Numeric> StatisticsQuery<'_, T> {
    /// Read one step only: `.step(measure)`, or `.step("channel_2")` when several steps run that handler.
    pub fn step<K>(mut self, step: impl StepSelector<K>) -> Self {
        self.step = Some(step.select());
        self
    }

    /// Refused while the field has no values: ask `ctx.samples(..).count()` first where a stream may be empty.
    pub async fn read(&self) -> Result<FieldStatistics<T>> {
        let Some(data_expression::Kind::Stream(FieldReference { identifier, field })) = &self.field.kind else {
            return Err(Error::Invalid("Read Statistics: Pass a Stream's Own Field, as in Rail::voltage()".into()));
        };
        let step = self.step.as_ref().map(|step| self.context.frozen_step(step)).transpose()?.unwrap_or_default();
        let request = EvidenceStatisticsRequest {
            stream: self.context.case_stream(identifier)?,
            field: field.clone(),
            step: step.clone(),
            ..Default::default()
        };
        let statistics = self.context.operation_with(request, None).await?.statistics.unwrap_or_default();
        if statistics.count == 0 {
            let within = if step.is_empty() { String::new() } else { format!(" in Step {step}") };
            return Err(Error::failure(
                Classification::Permanent,
                "empty_selection",
                format!("{identifier}.{field} Has No Values{within}"),
                "Ask ctx.samples(..).count() First Whether There Are Any",
            ));
        }
        FieldStatistics::of(&statistics)
    }
}

impl Drop for EndExecution {
    fn drop(&mut self) {
        let mut executions = self.executions.lock().expect("Execution Store Poisoned");
        if executions.get(&self.scope).is_some_and(|current| Arc::ptr_eq(current, &self.execution)) {
            executions.remove(&self.scope);
        }
        drop(executions);
        self.execution.clear().expect("Execution Resource Store Poisoned");
    }
}

impl<Q> OperationCall<'_, Q> {
    /// Override the Callee's Declared Policy for This Call Only; Fields Left Unset Keep the Declared Values.
    pub fn policy(mut self, policy: OperationPolicy) -> Self {
        self.policy = Some(policy);
        self
    }
}

impl<'a, Q: OperationInput + 'a> future::IntoFuture for OperationCall<'a, Q>
where
    Q::Response: 'a,
{
    type Output = Result<Q::Response>;
    type IntoFuture = FutureResult<'a, Q::Response>;

    fn into_future(self) -> Self::IntoFuture {
        Box::pin(self.context.call(self.request, self.policy))
    }
}

/* === Public Functions === */

/// Run a Template Handler With Its Context as the Current One.
pub(crate) fn scope<F: Future>(context: &Context, handler: F) -> impl Future<Output = F::Output> {
    HANDLER.scope(context.clone(), handler)
}

/// The Context of the Template Handler Now Running.
pub(crate) fn current() -> Option<Context> {
    HANDLER.try_with(Context::clone).ok()
}

pub(crate) fn clear(executions: &Executions) -> Result<()> {
    let retired = executions
        .lock()
        .map_err(|_| Error::Invalid("Execution Store Poisoned".into()))?
        .drain()
        .map(|(_, execution)| execution)
        .collect::<Vec<_>>();
    for execution in retired {
        execution.clear()?;
    }
    Ok(())
}

/* === Private Functions === */

pub(crate) fn timestamp(ns: i64) -> Timestamp {
    Timestamp {
        seconds: ns.div_euclid(1_000_000_000),
        nanos: ns.rem_euclid(1_000_000_000) as i32,
    }
}

pub(crate) fn timestamp_ns(at: &Timestamp) -> i64 {
    at.seconds.saturating_mul(1_000_000_000).saturating_add(i64::from(at.nanos))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use harmos_protocol::host::plugins::SettingsListResponse;
    use prost::Message;

    use super::{Context, Execution, Local, LocalHost, Names};
    use crate::documents::{TimeSeries, Trace};
    use crate::operation::FutureResult;
    use crate::templates::{DocumentPart, TraceabilitySetOptions};
    use crate::wire::host::evidence::{
        LogsAppendRequest, LogsAppendResponse, RecordsAppendRequest, RecordsAppendResponse, TraceabilityGetResponse,
        TraceabilitySetRequest, TraceabilitySetResponse,
    };
    use crate::wire::host::executions::{ProgressGetResponse, ProgressSetRequest, ProgressSetResponse};
    use crate::wire::host::{DocumentsAppendPartsRequest, DocumentsAppendPartsResponse};
    use crate::{Error, Origin, PluginRun, Result, Row, SettingValue, SettingValues, Severity, TestCase, Value, origin, setting_value};

    #[derive(dokime::Record)]
    struct Confirmed {
        #[dokime(label = "Confirmed")]
        value: bool,
    }

    #[derive(Default)]
    struct Host(Mutex<Vec<String>>);

    impl LocalHost for Host {
        fn call<'a>(&'a self, operation: &'static str, request: Vec<u8>) -> FutureResult<'a, Vec<u8>> {
            Box::pin(async move {
                let decode = |error| Error::Invalid(format!("Decode Context Fixture: {error}"));
                let (identity, response) = match operation {
                    "dokime.host.v1.evidence.Records/Append" => {
                        let request = RecordsAppendRequest::decode(request.as_slice()).map_err(decode)?;
                        assert_eq!(request.execution, "execution");
                        (request.request_id, RecordsAppendResponse { ordinal: 1, ..Default::default() }.encode_to_vec())
                    }
                    "dokime.host.v1.executions.Progress/Get" => return Ok(ProgressGetResponse::default().encode_to_vec()),
                    "dokime.host.v1.executions.Progress/Set" => {
                        let request = ProgressSetRequest::decode(request.as_slice()).map_err(decode)?;
                        (request.request_id, ProgressSetResponse::default().encode_to_vec())
                    }
                    "dokime.host.v1.evidence.Logs/Append" => {
                        let request = LogsAppendRequest::decode(request.as_slice()).map_err(decode)?;
                        assert_eq!(request.execution, "execution");
                        (request.request_id, LogsAppendResponse::default().encode_to_vec())
                    }
                    "dokime.host.v1.evidence.Traceability/Get" => return Ok(TraceabilityGetResponse::default().encode_to_vec()),
                    "dokime.host.v1.evidence.Traceability/Set" => {
                        let request = TraceabilitySetRequest::decode(request.as_slice()).map_err(decode)?;
                        (request.request_id, TraceabilitySetResponse::default().encode_to_vec())
                    }
                    "dokime.host.v1.Documents/AppendParts" => {
                        let request = DocumentsAppendPartsRequest::decode(request.as_slice()).map_err(decode)?;
                        // A Card Reads a Record Under Its Stored Name, Though Its Step Named the Struct's Field.
                        assert!(format!("{:?}", request.part).contains("identifier: \"capture.confirmed\""));
                        (request.request_id, DocumentsAppendPartsResponse { receipt: Some(Default::default()) }.encode_to_vec())
                    }
                    _ => panic!("Unexpected Context Operation: {operation}"),
                };
                self.0.lock().unwrap().push(identity);
                Ok(response)
            })
        }
    }

    #[tokio::test]
    async fn peer_operations_require_a_real_host_instead_of_a_simulated_response() {
        let host = Arc::new(Host::default());
        let context = Context::local(
            Local {
                host: host.clone(),
                scope: "execution".into(),
                attempt: 1,
            },
            Execution::new(TestCase::default(), Origin::default()),
            Arc::new(()),
        );
        let error = context.operation(crate::untyped("example.measure", serde_json::json!({"channel": 1}))).await.unwrap_err();
        let Error::Failure(failure) = error else {
            panic!("Expected a Structured Refusal");
        };
        assert_eq!(failure.code, "testing_host_unsupported");
        assert_eq!(failure.action, "Exercise This Operation Against a Real Host");
        assert!(host.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn every_context_write_names_its_own_request() -> Result<()> {
        let host = Arc::new(Host::default());
        let origin = Origin {
            kind: Some(origin::Kind::PluginRun(PluginRun {
                template: "capture.confirmation".into(),
                ..Default::default()
            })),
        };
        let mut context = Context::local(
            Local {
                host: host.clone(),
                scope: "execution".into(),
                attempt: 1,
            },
            Execution::new(TestCase::default(), origin),
            Arc::new(()),
        );

        let records = ["confirmed", "confirmed_again"].map(|record| (record.to_owned(), format!("capture.{record}")));
        context.names = Arc::new(Names {
            records: records.into(),
            ..Default::default()
        });
        context.record(Confirmed { value: true }).await?;
        context.record_as(&Confirmed::named("Confirmed Again", "confirmed_again"), Confirmed { value: true }).await?;
        context.progress(1, 2, "").await?;
        context.log(Severity::Info, "").await?;
        context.traceability_with("serial", Value::default(), TraceabilitySetOptions::default()).await?;
        let confirmed = TimeSeries {
            y: vec![Trace::from(Confirmed::value())],
            ..Default::default()
        };
        context.document(DocumentPart::Card(Box::new(confirmed.into())), "").await?;
        let requests = host.0.lock().unwrap().clone();
        assert_eq!(requests.iter().collect::<std::collections::HashSet<_>>().len(), 6);
        assert!(requests.iter().all(|request| !request.is_empty()));
        Ok(())
    }

    struct Settings;

    impl LocalHost for Settings {
        fn call<'a>(&'a self, operation: &'static str, _: Vec<u8>) -> FutureResult<'a, Vec<u8>> {
            Box::pin(async move {
                assert_eq!(operation, "harmos.plugin.v1.plugins.Settings/List");
                let values = [
                    ("interval", setting_value::Value::Duration(prost_types::Duration { seconds: 2, nanos: 500_000_000 })),
                    ("negative", setting_value::Value::Duration(prost_types::Duration { seconds: -1, nanos: 0 })),
                    ("label", setting_value::Value::Text("Bench".into())),
                ];
                let value = SettingValues {
                    values: values.into_iter().map(|(name, value)| (name.into(), SettingValue { value: Some(value) })).collect(),
                };
                Ok(SettingsListResponse { value: Some(value), ..Default::default() }.encode_to_vec())
            })
        }
    }

    #[tokio::test]
    async fn duration_settings_decode_saved_durations_and_refuse_other_values() -> Result<()> {
        let context = Context::local(
            Local {
                host: Arc::new(Settings),
                scope: "execution".into(),
                attempt: 1,
            },
            Execution::new(TestCase::default(), Origin::default()),
            Arc::new(()),
        );
        assert_eq!(context.setting::<Duration>("interval").await?, Duration::from_millis(2_500));
        for refused in ["negative", "label", "missing"] {
            assert!(matches!(context.setting::<Duration>(refused).await, Err(Error::Invalid(_))), "{refused}");
        }
        Ok(())
    }

    struct Backend;

    impl LocalHost for Backend {
        fn call<'a>(&'a self, operation: &'static str, _: Vec<u8>) -> FutureResult<'a, Vec<u8>> {
            Box::pin(async move {
                assert_eq!(operation, "dokime.host.v1.Backend/Environment");
                Ok(crate::wire::host::BackendEnvironmentResponse {
                    backend_pid: 4242,
                    in_step: true,
                    ..Default::default()
                }
                .encode_to_vec())
            })
        }
    }

    #[tokio::test]
    async fn operation_context_reads_the_backend_environment() -> Result<()> {
        let context = crate::operations::Context::from_inner(Context::local(
            Local {
                host: Arc::new(Backend),
                scope: String::new(),
                attempt: 1,
            },
            Execution::new(TestCase::default(), Origin::default()),
            Arc::new(()),
        ));
        let environment = context.environment().await?;
        assert_eq!((environment.backend_pid, environment.in_step), (4242, true));
        Ok(())
    }
}
