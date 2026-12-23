/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Composed Templates and Generated Execution Operations

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    any::TypeId,
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

// Third Party Imports
use ::harmos::Visibility;
use ::harmos::plugin;
use prost_reflect::{DynamicMessage, ReflectMessage};

// Local Imports
use crate::plugin::{
    CriteriaEvaluateResponse, ExecutionsCleanupResponse, ExecutionsInitializeResponse, StepsExecuteResponse, TestCasesMaterializeResponse,
};
use crate::wire::model;
use crate::{
    Context, Error, OperationPolicy, Parameters, Result,
    authoring::{build_identifier, code_name, function, plugin_member},
    context::Executions,
    message::Wire,
    operation::{self, Action, Handler},
    parameters,
    plugin::Prompt,
    rows::{Named, RecordType, Stream, StreamType},
    stream::{ObserverType, Producer, Registration},
};
use crate::{Document, Metadata, Parameter, TestCase, TestCaseTemplate, Value};
use dokime_protocol::plugin::{
    CriteriaEvaluateRequest, ExecutionsCleanupRequest, ExecutionsInitializeRequest, StepsExecuteRequest, TestCasesMaterializeRequest,
    criteria_evaluate_response::Answer,
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

type Materialize = dyn Fn(&HashMap<String, Value>) -> Result<Case> + Send + Sync;

/* === Structs === */

/// Builds a case from its parameter values, as in `Materializer::new(|parameters: SweepParameters| Ok(Case { .. }))`.
///
/// It runs when a case is created and again when the case runs, so it depends on nothing but the parameters.
#[derive(Clone)]
pub struct Materializer(Arc<Materialize>);

/// What one case runs, composed with `..Case::default()`; a part left out stays as the template declares it.
#[derive(Default)]
pub struct Case {
    pub steps: Option<Vec<Step>>,
    pub criteria: Option<Vec<Criterion>>,
    pub streams: Option<Vec<TemplateStream>>,
}

/// One procedure step; compose it with `..Step::new(label, handler)`.
#[derive(Clone)]
pub struct Step {
    pub identifier: String,
    pub label: String,
    pub description: String,
    pub handler: Action<()>,
    pub policy: Option<OperationPolicy>,
    pub repeatable: bool,
    pub replay_safe: bool,
}

/// One pass or fail criterion; compose it with `..Criterion::new(label, handler)`.
#[derive(Clone)]
pub struct Criterion {
    pub identifier: String,
    pub label: String,
    pub description: String,
    pub handler: Action<Answer>,
    pub policy: Option<OperationPolicy>,
    pub replay_safe: bool,
}

/// An inert template; compose it with `..Template::of::<T>()`.
pub struct Template {
    pub kind: TemplateKind,
    pub identifier: String,
    pub label: String,
    pub description: String,
    pub tags: Vec<String>,
    pub parameters: TemplateParameters,
    pub parameter_groups: Vec<Metadata>,
    pub execution_document: Option<Document>,
    pub cycle_document: Option<Document>,
    pub steps: Vec<Step>,
    pub criteria: Vec<Criterion>,
    /// The observers this template samples; their streams and records come with them.
    pub observers: Vec<ObserverType>,
    /// The streams it captures that none of its observers feeds, such as `Waveform::stream().into()` for its steps to
    /// write with `ctx.sample`.
    pub streams: Vec<TemplateStream>,
    pub records: Vec<RecordType>,
    pub prompts: Vec<Prompt>,
    pub initialize: Option<Action<()>>,
    pub cleanup: Option<Action<()>>,
    pub materialize: Option<Materializer>,
}

/// The author type a template was declared for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplateKind(TypeId);

/// The parameters a template declares, as in `TemplateParameters::of::<SweepParameters>()`.
#[derive(Default)]
pub struct TemplateParameters(Vec<Parameter>);

/// A stream a template captures: one it feeds, one its plugin feeds or its steps write, or another plugin's.
pub struct TemplateStream(Captured);

// A Template Being Assembled From Its Composed Values.
pub(crate) struct Composed {
    pub(crate) marker: TypeId,
    definition: TestCaseTemplate,
    initialize: Option<Action<()>>,
    cleanup: Option<Action<()>>,
    steps: Vec<Step>,
    criteria: Vec<Criterion>,
    streams: Vec<String>,
    external_streams: HashSet<String>,
    // Streams Another Part of the Plugin Feeds or, When None Does, the Steps Write.
    pub(crate) plugin_streams: Vec<StreamType>,
    pub(crate) producers: Vec<Producer>,
    materialize: Option<Materializer>,
    errors: Vec<String>,
    // Records the Template Lists; the Plugin Stores Each Once.
    pub(crate) records: Vec<RecordType>,
    pub(crate) prompts: Vec<crate::Prompt>,
    // Observers the Template Lists; the Plugin Registers Each Once.
    pub(crate) observers: Vec<ObserverType>,
}

/// Every Stream and Record a Plugin Declares, by Local Identifier, With the Name Each Is Stored Under.
#[derive(Default)]
pub(crate) struct Names {
    pub streams: HashMap<String, String>,
    pub records: HashMap<String, String>,
}

// A Validated Template: Its Frozen Case Skeleton and the Handlers Behind Each Operation.
pub(crate) struct Parts {
    pub definition: TestCaseTemplate,
    pub procedure: Arc<Procedure>,
    pub initialize: Option<Action<()>>,
    pub cleanup: Option<Action<()>>,
    pub producers: Vec<(StreamType, Registration)>,
}

/// The Members a Template Declares, Each Under the Operation It Registers, and What Picks a Case's From Them.
#[derive(Default)]
pub(crate) struct Procedure {
    plugin: String,
    pub template: String,
    pub steps: Vec<Step>,
    pub criteria: Vec<Criterion>,
    streams: Vec<String>,
    materialize: Option<Materializer>,
}

/// A Case as the Host Freezes It, With the Handler and Arguments Behind Each Member.
pub(crate) struct BoundCase {
    pub message: TestCase,
    pub steps: Vec<Member<()>>,
    pub criteria: Vec<Member<Answer>>,
}

pub(crate) struct Member<T> {
    pub identifier: String,
    pub operation: String,
    pub handler: Action<T>,
}

/// The Step an Evidence Query Reads: Every Step One Function Runs, or the One an Identifier Names.
pub enum SelectedStep {
    Identifier(String),
    Handler(String, Option<TypeId>),
}

/* === Enums === */

enum Captured {
    Fed(Producer),
    Plugin(StreamType),
    External(String),
}

/* === Traits === */

/// What `.step(..)` takes: a step's handler, or its identifier within the case when several steps share that handler.
pub trait StepSelector<Kind> {
    #[doc(hidden)]
    fn select(self) -> SelectedStep;
}

/// What Choosing a Case's Steps and Its Criteria Have in Common.
trait Choice: Clone {
    const KIND: &'static str;
    fn identifier(&mut self) -> &mut String;
    fn label(&self) -> &str;
    fn function(&self) -> Option<TypeId>;
}

/* === Implementations === */

impl Choice for Step {
    const KIND: &'static str = "Step";
    fn identifier(&mut self) -> &mut String {
        &mut self.identifier
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn function(&self) -> Option<TypeId> {
        self.handler.function
    }
}

impl Choice for Criterion {
    const KIND: &'static str = "Criterion";
    fn identifier(&mut self) -> &mut String {
        &mut self.identifier
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn function(&self) -> Option<TypeId> {
        self.handler.function
    }
}

impl StepSelector<()> for &str {
    fn select(self) -> SelectedStep {
        SelectedStep::Identifier(self.into())
    }
}

impl<H> StepSelector<(Context,)> for H
where
    H: for<'a> AsyncFn(&'a Context) -> Result<()> + 'static,
{
    fn select(self) -> SelectedStep {
        SelectedStep::Handler(code_name::<H>(false), function::<H>())
    }
}

impl<H, A> StepSelector<(Context, A)> for H
where
    H: for<'a> AsyncFn(&'a Context, A) -> Result<()> + 'static,
{
    fn select(self) -> SelectedStep {
        SelectedStep::Handler(code_name::<H>(false), function::<H>())
    }
}

impl SelectedStep {
    /// The Frozen Step It Names, or What to Name Instead.
    pub(crate) fn resolve(&self, case: &TestCase, template: &str, procedure: Option<&Procedure>) -> Result<String> {
        let prefix = format!("{template}.");
        let identities = case.steps.iter().filter_map(|step| Some((step.metadata.as_ref()?.identifier.as_str(), &step.operation)));
        let identities = identities.collect::<Vec<_>>();
        let local = |identity: &str| identity.strip_prefix(&prefix).unwrap_or(identity).to_owned();
        let declared = procedure.map_or(&[][..], |procedure| &procedure.steps);
        let found = identities.iter().filter(|(identity, operation)| match self {
            Self::Identifier(name) => identity == name || local(identity) == *name,
            Self::Handler(_, function) => {
                function.is_some() && declared.iter().any(|step| step.identifier == **operation && step.handler.function == *function)
            }
        });
        let found = found.map(|(identity, _)| *identity).collect::<Vec<_>>();
        if let [identity] = found[..] {
            return Ok(identity.into());
        }
        let list = |identities: &[&str]| match identities {
            [] => "None".into(),
            _ => identities.iter().map(|identity| local(identity)).collect::<Vec<_>>().join(", "),
        };
        let (Self::Identifier(name) | Self::Handler(name, _)) = self;
        let all = identities.iter().map(|(identity, _)| *identity).collect::<Vec<_>>();
        Err(Error::Invalid(if found.is_empty() {
            format!("Select Step {name}: Name a Step This Case Runs: {}", list(&all))
        } else {
            format!("Select Step {name}: Several Steps Run It, So Name One by Its Identifier: {}", list(&found))
        }))
    }
}

impl Materializer {
    pub fn new<P: Parameters>(build: impl Fn(P) -> Result<Case> + Send + Sync + 'static) -> Self {
        Self(Arc::new(move |parameters| build(P::read(parameters)?)))
    }
}

impl Procedure {
    /// Build the Case of These Parameter Values.
    pub(crate) fn bind(&self, parameters: &HashMap<String, Value>) -> Result<BoundCase> {
        let case = self.materialize.as_ref().map_or_else(|| Ok(Case::default()), |materialize| (materialize.0)(parameters))?;
        let mut message = TestCase {
            parameters: parameters.clone(),
            streams: self.streams(case.streams)?,
            ..Default::default()
        };
        let mut steps = Vec::new();
        for (declared, step) in self.select(case.steps, &self.steps)? {
            if step.policy.is_some() && step.policy != declared.policy
                || step.replay_safe && !declared.replay_safe
                || step.repeatable && !declared.repeatable
            {
                return Err(misplaced(&step));
            }
            message.steps.push(model::Step {
                metadata: Some(step.metadata()),
                operation: declared.identifier.clone(),
                repeatable: declared.repeatable,
            });
            steps.push(Member {
                identifier: step.identifier,
                operation: declared.identifier.clone(),
                handler: step.handler,
            });
        }
        let mut criteria = Vec::new();
        for (declared, criterion) in self.select(case.criteria, &self.criteria)? {
            if criterion.policy.is_some() && criterion.policy != declared.policy || criterion.replay_safe && !declared.replay_safe {
                return Err(misplaced(&criterion));
            }
            message.criteria.push(model::Criterion {
                metadata: Some(criterion.metadata()),
                operation: declared.identifier.clone(),
            });
            criteria.push(Member {
                identifier: criterion.identifier,
                operation: declared.identifier.clone(),
                handler: criterion.handler,
            });
        }
        Ok(BoundCase { message, steps, criteria })
    }

    /// Build a Frozen Case Again to Run It, Refusing One Its Materializer No Longer Builds.
    pub(crate) fn rebind(&self, frozen: &TestCase) -> Result<BoundCase> {
        let bound = self.bind(&frozen.parameters)?;
        if bound.message != *frozen {
            return Err(Error::Invalid(format!(
                "Run {}: Create the Case Again; Its Materializer No Longer Builds the Same Case From These Parameters",
                self.template
            )));
        }
        Ok(bound)
    }

    /// A Case's Members Under Their Qualified Identifiers, Each With the Declared One Whose Operation Runs It.
    fn select<'a, M: Choice>(&self, chosen: Option<Vec<M>>, declared: &'a [M]) -> Result<Vec<(&'a M, M)>> {
        let Some(chosen) = chosen else { return Ok(declared.iter().map(|item| (item, item.clone())).collect()) };
        let mut seen = HashSet::new();
        let mut selected = Vec::new();
        for mut item in chosen {
            let (kind, function) = (M::KIND, item.function());
            let action = format!("Materialize {kind} {}", item.label());
            let Some(source) = declared.iter().find(|entry| function.is_some() && entry.function() == function) else {
                return Err(Error::Invalid(format!("{action}: Pass a Function the Template Declares as a {kind}")));
            };
            let identifier = item.identifier();
            if identifier.is_empty() || !seen.insert(identifier.clone()) {
                return Err(Error::Invalid(format!("{action}: Give It an identifier No Other {kind} of the Case Has, Not {identifier:?}")));
            }
            *identifier = build_identifier(&self.template, identifier, false);
            selected.push((source, item));
        }
        Ok(selected)
    }

    fn streams(&self, chosen: Option<Vec<TemplateStream>>) -> Result<Vec<String>> {
        let Some(chosen) = chosen else { return Ok(self.streams.clone()) };
        let mut streams = Vec::new();
        for TemplateStream(stream) in chosen {
            let stream = match stream {
                Captured::Fed(producer) => plugin_member(&self.plugin, &producer.stream.identifier),
                Captured::Plugin(stream) => plugin_member(&self.plugin, &stream.identifier),
                Captured::External(identifier) => identifier,
            };
            if !self.streams.contains(&stream) {
                return Err(Error::Invalid(format!("Materialize Stream {stream}: List It on the Template First")));
            }
            if !streams.contains(&stream) {
                streams.push(stream);
            }
        }
        Ok(streams)
    }
}

impl Names {
    /// Give Every Stream and Record a Document Reads by Its Local Name the Name It Is Stored Under.
    pub(crate) fn qualify<T: ReflectMessage + Default>(&self, document: &mut T) -> Result<()> {
        let mut message = document.transcode_to_dynamic();
        qualify(&mut message, self);
        *document = message.transcode_to().map_err(|error| Error::Invalid(format!("Qualify Document References: {error}")))?;
        Ok(())
    }
}

impl Step {
    pub fn new<H>(label: impl Into<String>, handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context) -> Result<()> + Send + Sync + 'static,
    {
        Self {
            identifier: code_name::<H>(false),
            ..Self::of(label.into(), Handler::new(handler))
        }
    }

    /// A step whose handler takes `arguments` after the context, so several steps share one handler.
    pub fn with_arguments<H, A>(label: impl Into<String>, handler: H, arguments: A) -> Self
    where
        H: for<'a> AsyncFn(&'a Context, A) -> Result<()> + Send + Sync + 'static,
        A: Clone + Send + Sync + 'static,
    {
        Self {
            identifier: code_name::<H>(false),
            ..Self::of(label.into(), Handler::with_arguments(handler, arguments))
        }
    }

    fn of(label: String, handler: Action<()>) -> Self {
        Self {
            identifier: String::new(),
            label,
            description: String::new(),
            handler,
            policy: None,
            repeatable: false,
            replay_safe: false,
        }
    }

    fn metadata(&self) -> Metadata {
        Metadata {
            identifier: self.identifier.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            ..Default::default()
        }
    }
}

impl Criterion {
    /// `handler` answers pass or fail as a `bool`, or returns what it judged as one [`Check`](crate::templates::Check) or a list.
    pub fn new<H, V>(label: impl Into<String>, handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context) -> Result<V> + Send + Sync + 'static,
        V: Into<Answer> + 'static,
    {
        Self::of::<H>(label.into(), Handler::new(async move |context: &Context| Ok(handler(context).await?.into())))
    }

    /// A criterion whose handler takes `arguments` after the context, so several criteria share one handler.
    pub fn with_arguments<H, A, V>(label: impl Into<String>, handler: H, arguments: A) -> Self
    where
        H: for<'a> AsyncFn(&'a Context, A) -> Result<V> + Send + Sync + 'static,
        A: Clone + Send + Sync + 'static,
        V: Into<Answer> + 'static,
    {
        let handler = async move |context: &Context, arguments: A| Ok(handler(context, arguments).await?.into());
        Self::of::<H>(label.into(), Handler::with_arguments(handler, arguments))
    }

    fn of<H: 'static>(label: String, mut handler: Action<Answer>) -> Self {
        // The Author's Own Function Names the Criterion, Not the Closure Around It.
        handler.function = function::<H>();
        Self {
            identifier: code_name::<H>(false),
            label,
            description: String::new(),
            handler,
            policy: None,
            replay_safe: false,
        }
    }

    fn metadata(&self) -> Metadata {
        Metadata {
            identifier: self.identifier.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            ..Default::default()
        }
    }
}

impl TemplateParameters {
    pub fn of<T: Parameters>() -> Self {
        Self(T::declare())
    }
}

impl From<Producer> for TemplateStream {
    fn from(producer: Producer) -> Self {
        Self(Captured::Fed(producer))
    }
}

/// A stream another part of the plugin feeds or, when none does, the template's steps write with `ctx.sample`.
impl<T: Stream> From<Named<T>> for TemplateStream {
    fn from(stream: Named<T>) -> Self {
        Self(Captured::Plugin(StreamType::from(&stream)))
    }
}

impl TemplateStream {
    /// Another plugin's stream, by its full identifier.
    pub fn external(identifier: impl Into<String>) -> Self {
        Self(Captured::External(identifier.into()))
    }
}

impl Template {
    pub fn of<T: 'static>() -> Self {
        Self {
            kind: TemplateKind(TypeId::of::<T>()),
            identifier: code_name::<T>(true),
            label: crate::authoring::type_label::<T>(),
            description: String::new(),
            tags: Vec::new(),
            parameters: TemplateParameters::default(),
            parameter_groups: Vec::new(),
            execution_document: None,
            cycle_document: None,
            steps: Vec::new(),
            criteria: Vec::new(),
            observers: Vec::new(),
            streams: Vec::new(),
            records: Vec::new(),
            prompts: Vec::new(),
            initialize: None,
            cleanup: None,
            materialize: None,
        }
    }

    pub(crate) fn compose(self) -> Composed {
        let mut composed = Composed {
            marker: self.kind.0,
            definition: TestCaseTemplate {
                metadata: Some(Metadata {
                    identifier: self.identifier.clone(),
                    label: self.label,
                    description: self.description,
                    ..Default::default()
                }),
                materialize: build_identifier(&self.identifier, "materialize", false),
                cleanup: Some(build_identifier(&self.identifier, "cleanup", false)),
                parameters: self.parameters.0,
                parameter_groups: self.parameter_groups,
                execution_document: self.execution_document,
                cycle_document: self.cycle_document,
                tags: self.tags,
                ..Default::default()
            },
            initialize: self.initialize,
            cleanup: self.cleanup,
            steps: self.steps,
            criteria: self.criteria,
            streams: Vec::new(),
            external_streams: HashSet::new(),
            plugin_streams: Vec::new(),
            producers: Vec::new(),
            materialize: self.materialize,
            errors: Vec::new(),
            records: self.records,
            prompts: self.prompts.into_iter().map(Into::into).collect(),
            observers: self.observers,
        };
        for observer in &composed.observers {
            composed.streams.extend(observer.streams.iter().map(|stream| stream.identifier.clone()));
        }
        for TemplateStream(stream) in self.streams {
            composed.streams.push(match stream {
                Captured::Fed(producer) => {
                    let identifier = producer.stream.identifier.clone();
                    composed.producers.push(producer);
                    identifier
                }
                Captured::Plugin(stream) => {
                    let identifier = stream.identifier.clone();
                    composed.plugin_streams.push(stream);
                    identifier
                }
                Captured::External(identifier) => {
                    composed.external_streams.insert(identifier.clone());
                    identifier
                }
            });
        }
        composed
    }
}

impl Composed {
    pub(crate) fn identifier(&self) -> &str {
        &self.definition.metadata.as_ref().expect("Template Metadata").identifier
    }

    pub(crate) fn bind(mut self, suite: &str) -> Self {
        if let Err(error) = validate_names([self.identifier()], "Template") {
            self.errors.push(error.to_string());
        }
        if let Err(error) = validate_names(
            self.steps
                .iter()
                .map(|step| step.identifier.as_str())
                .chain(self.criteria.iter().map(|criterion| criterion.identifier.as_str()))
                .chain(self.prompts.iter().filter_map(|prompt| prompt.metadata.as_ref().map(|metadata| metadata.identifier.as_str())))
                .chain(self.streams.iter().map(String::as_str)),
            "Template Member",
        ) {
            self.errors.push(error.to_string());
        }
        let invalid = self.definition.parameters.iter().filter_map(|parameter| parameters::validate(parameter).err());
        self.errors.extend(invalid.map(|error| error.to_string()));
        let local = self.identifier().to_owned();
        let identifier = build_identifier(suite, &local, false);
        self.definition.metadata.as_mut().expect("Template Metadata").identifier = identifier.clone();
        self.definition.materialize = build_identifier(&identifier, "materialize", false);
        self.definition.cleanup = Some(build_identifier(&identifier, "cleanup", false));
        for step in &mut self.steps {
            step.identifier = build_identifier(&identifier, &step.identifier, false);
        }
        for criterion in &mut self.criteria {
            criterion.identifier = build_identifier(&identifier, &criterion.identifier, false);
        }
        for prompt in &mut self.prompts {
            let metadata = prompt.metadata.as_mut().expect("Prompt Metadata");
            metadata.identifier = build_identifier(&identifier, &metadata.identifier, false);
            prompt.template = identifier.clone();
        }
        self
    }

    /// Documents May Read Every Stream and Record in `names`, Listed by This Template or Not.
    pub(crate) fn parts(mut self, plugin: &str, names: &Names) -> Result<Parts> {
        if !self.errors.is_empty() {
            return Err(Error::Invalid(self.errors.join("; ")));
        }
        for stream in &mut self.streams {
            if !self.external_streams.contains(stream) {
                *stream = plugin_member(plugin, stream);
            }
        }
        for document in self.definition.execution_document.iter_mut().chain(&mut self.definition.cycle_document) {
            names.qualify(document)?;
            if let Err(warning) = document.validate_card_identities() {
                tracing::warn!("{warning}");
            }
        }
        let producers = self.producers.into_iter().map(|mut producer| {
            producer.stream.identifier = plugin_member(plugin, &producer.stream.identifier);
            (producer.stream, producer.register)
        });
        let producers = producers.collect();
        let identifier = self.definition.metadata.as_ref().expect("Template Metadata").identifier.clone();
        validate_names(
            self.steps
                .iter()
                .map(|step| step.identifier.as_str())
                .chain(self.criteria.iter().map(|criterion| criterion.identifier.as_str()))
                .chain(self.prompts.iter().filter_map(|prompt| prompt.metadata.as_ref().map(|metadata| metadata.identifier.as_str())))
                .chain(self.streams.iter().map(String::as_str)),
            "Template Member",
        )?;
        validate_names(self.steps.iter().map(|step| step.identifier.as_str()), "Step")?;
        validate_names(self.criteria.iter().map(|criterion| criterion.identifier.as_str()), "Criterion")?;
        validate_names(
            self.definition
                .parameters
                .iter()
                .map(|parameter| parameter.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str())),
            "Parameter",
        )?;
        validate_names(self.definition.parameter_groups.iter().map(|group| group.identifier.as_str()), "Parameter Group")?;
        validate_names(self.streams.iter().map(String::as_str), "Execution Stream")?;
        let mut procedure = Procedure {
            plugin: plugin.into(),
            template: identifier.clone(),
            steps: self.steps,
            criteria: self.criteria,
            streams: self.streams,
            materialize: None,
        };
        let declared = procedure.bind(&HashMap::new())?.message;
        procedure.materialize = self.materialize;
        // Declare the Procedure on the Template So Catalogs Show It Before Materialization.
        self.definition.steps = declared.steps;
        if self.initialize.is_none() && !declared.streams.is_empty() {
            self.initialize = Some(operation::action(async |_: &Context| Ok(())));
        }
        if self.initialize.is_some() {
            self.definition.initialize = Some(build_identifier(&identifier, "initialize", false));
        }
        Ok(Parts {
            definition: self.definition,
            procedure: Arc::new(procedure),
            initialize: self.initialize,
            cleanup: self.cleanup,
            producers,
        })
    }

    // Templates Declaring the Same Plugin Stream Share Its First Registration.
    pub(crate) fn register(
        self, root: &str, mut plugin: plugin::Plugin, executions: Executions, streams: &mut BTreeMap<String, StreamType>,
    ) -> Result<(TestCaseTemplate, plugin::Plugin)> {
        let Parts {
            definition,
            procedure,
            initialize,
            cleanup,
            producers,
        } = self.parts(root, &executions.names)?;
        let identifier = definition.metadata.as_ref().expect("Template Metadata").identifier.clone();
        for declared in &procedure.steps {
            let (store, procedure, operation) = (executions.clone(), procedure.clone(), declared.identifier.clone());
            let handler = operation::wire(
                operation.clone(),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<StepsExecuteRequest>| {
                    let context = Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &procedure)?;
                    let steps = procedure.rebind(context.test_case()?)?.steps;
                    let step = steps
                        .iter()
                        .find(|step| step.identifier == request.step && step.operation == operation)
                        .ok_or_else(|| Error::Invalid("Step Does Not Match the Frozen Test Case".into()))?;
                    crate::inputs::prepare(&context).await?;
                    step.handler.execute(&context).await?;
                    Ok(Wire(StepsExecuteResponse {}))
                },
            );
            let handler = operation::declared(handler, declared.policy.clone(), declared.replay_safe);
            plugin = plugin.register(|registrar| registrar.register(handler))?;
        }
        for declared in &procedure.criteria {
            let (store, procedure, operation) = (executions.clone(), procedure.clone(), declared.identifier.clone());
            let handler = operation::wire(
                operation.clone(),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<CriteriaEvaluateRequest>| {
                    let context = Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &procedure)?;
                    let criteria = procedure.rebind(context.test_case()?)?.criteria;
                    let criterion = criteria
                        .iter()
                        .find(|criterion| criterion.identifier == request.criterion && criterion.operation == operation)
                        .ok_or_else(|| Error::Invalid("Criterion Does Not Match the Frozen Test Case".into()))?;
                    crate::inputs::prepare(&context).await?;
                    let answer = Some(criterion.handler.execute(&context).await?);
                    Ok(Wire(CriteriaEvaluateResponse { answer }))
                },
            );
            let handler = operation::declared(handler, declared.policy.clone(), declared.replay_safe);
            plugin = plugin.register(|registrar| registrar.register(handler))?;
        }
        let materialized = procedure.clone();
        plugin = plugin.register(|registrar| {
            registrar.register(operation::wire(
                definition.materialize.clone(),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<TestCasesMaterializeRequest>| {
                    if transport.scope().is_ok() {
                        return Err(Error::Invalid("Materialization Requires an Empty Execution Scope".into()));
                    }
                    if request.template != materialized.template {
                        return Err(Error::Invalid("Materialization Names a Different Template".into()));
                    }
                    let case = materialized.bind(&request.parameters)?.message;
                    Ok(Wire(TestCasesMaterializeResponse { test_case: Some(case) }))
                },
            ))
        })?;
        if let Some(initialize) = initialize {
            let operation = build_identifier(&identifier, "initialize", false);
            let (store, procedure) = (executions.clone(), procedure.clone());
            plugin = plugin.register(|registrar| {
                registrar.register(operation::wire(
                    operation,
                    Visibility::Protected,
                    async move |transport: &plugin::Context, Wire(request): Wire<ExecutionsInitializeRequest>| {
                        let context =
                            Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &procedure)?;
                        procedure.rebind(context.test_case()?)?;
                        crate::inputs::prepare(&context).await?;
                        initialize.execute(&context).await?;
                        Ok(Wire(ExecutionsInitializeResponse {}))
                    },
                ))
            })?;
        }
        // Always Expose Cleanup So Even a Template Without a User Hook Releases Its Store.
        let store = executions.clone();
        plugin = plugin.register(|registrar| {
            registrar.register(operation::wire(
                definition.cleanup.clone().expect("SDK Cleanup Operation"),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<ExecutionsCleanupRequest>| {
                    let context = Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &procedure)?;
                    let _end = context.end(store.clone());
                    let context = context.with_termination(request.termination)?;
                    if let Some(cleanup) = &cleanup {
                        crate::inputs::prepare(&context).await?;
                        cleanup.execute(&context).await?;
                    }
                    Ok(Wire(ExecutionsCleanupResponse {}))
                },
            ))
        })?;
        for (stream, register) in producers {
            match streams.get(&stream.identifier) {
                Some(shared) if shared.message != stream.message => {
                    return Err(Error::Invalid(format!("Declare Stream {}: Share One Row Message Across Templates", stream.identifier)));
                }
                Some(_) => {}
                None => {
                    plugin = register(plugin, executions.clone(), root)?;
                    streams.insert(stream.identifier.clone(), stream);
                }
            }
        }
        Ok((definition, plugin))
    }
}

/* === Public Functions === */

pub(crate) fn validate_names<'a>(names: impl IntoIterator<Item = &'a str>, kind: &str) -> Result<()> {
    let mut seen = HashSet::new();
    for name in names {
        if name.is_empty() || !seen.insert(name) {
            return Err(Error::Invalid(format!(
                "Declare {kind}: Supply Unique Nonempty Code Identifiers, Including for Anonymous Handlers: {name}"
            )));
        }
    }
    Ok(())
}

/* === Private Functions === */

fn misplaced<M: Choice>(item: &M) -> Error {
    let (kind, label) = (M::KIND, item.label());
    Error::Invalid(format!("Materialize {kind} {label}: State How It Runs on the Template's {kind}, Not on the Case's"))
}

fn qualify(message: &mut DynamicMessage, names: &Names) {
    let kind = message.descriptor().full_name().to_owned();
    for (field, value) in message.fields_mut() {
        let renamed = match (kind.as_str(), field.name()) {
            ("dokime.model.v1.DataExpression", "stream") => Some((&names.streams, "identifier")),
            ("dokime.model.v1.DataExpression", "record") => Some((&names.records, "identifier")),
            ("dokime.model.v1.TransformExpression", "at") => Some((&names.records, "record_type")),
            ("dokime.model.v1.TransformExpression", "time_between") | ("dokime.model.v1.Plot", "marker_records") => {
                Some((&names.records, ""))
            }
            _ => None,
        };
        let children: Vec<&mut prost_reflect::Value> = match value {
            prost_reflect::Value::List(values) => values.iter_mut().collect(),
            prost_reflect::Value::Map(values) => values.values_mut().collect(),
            value => vec![value],
        };
        for child in children {
            if let prost_reflect::Value::Message(child) = child {
                if let Some((names, name)) = renamed
                    && let Some(prost_reflect::Value::String(local)) = child.get_field_by_name_mut(name)
                {
                    rename(local, names);
                }
                qualify(child, names);
            } else if let (Some((names, "")), prost_reflect::Value::String(local)) = (renamed, child) {
                rename(local, names);
            }
        }
    }
}

fn rename(local: &mut String, names: &HashMap<String, String>) {
    if let Some(name) = names.get(local.as_str()) {
        local.clone_from(name);
    }
}

/* === Tests === */
