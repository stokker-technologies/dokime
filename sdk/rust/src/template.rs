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
    collections::{HashMap, HashSet},
    mem,
    sync::Arc,
};

// Third Party Imports
use ::harmos::Visibility;
use ::harmos::plugin;
use prost_reflect::{DynamicMessage, ReflectMessage};

// Local Imports
use crate::plugin::{
    BinaryObserver, CriteriaEvaluateResponse, ExecutionsCleanupResponse, ExecutionsInitializeResponse, Observer, PluginStream,
    StepsExecuteResponse, TestCasesMaterializeResponse, TextObserver, WindowObserver,
};
use crate::wire::model;
use crate::{
    Context, Error, Message, OperationPolicy, Payload, Record, Result, Stream,
    authoring::{build_identifier, code_name, plugin_member},
    context::Executions,
    data,
    message::Wire,
    operation::{self, Action},
    plugin::Prompt,
    stream::Registration,
};
use crate::{Document, Metadata, Parameter, TestCase, TestCaseTemplate, Value};
use dokime_protocol::plugin::{
    CriteriaEvaluateRequest, ExecutionsCleanupRequest, ExecutionsInitializeRequest, StepsExecuteRequest, TestCasesMaterializeRequest,
};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// Rewrites the frozen case for the chosen parameter values.
pub type Materializer = Arc<dyn Fn(TestCase, &HashMap<String, Value>) -> Result<TestCase> + Send + Sync>;
// A Stream or Observer Registration With Its Stream and Row Message.
pub(crate) type Producer = (String, String, Registration);

/* === Structs === */

/// One procedure step; compose it with `..Step::new(label, handler)`.
#[derive(Clone)]
pub struct Step {
    pub id: String,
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
    pub id: String,
    pub label: String,
    pub description: String,
    pub handler: Action<bool>,
    pub policy: Option<OperationPolicy>,
    pub replay_safe: bool,
}

/// An inert template; compose it with `..Template::of::<T>()`. Its materializer never creates execution resources.
pub struct Template {
    pub kind: TemplateKind,
    pub id: String,
    pub label: String,
    pub description: String,
    pub tags: Vec<String>,
    pub parameters: TemplateParameters,
    pub parameter_groups: Vec<Metadata>,
    pub execution_document: Option<Document>,
    pub cycle_document: Option<Document>,
    pub steps: Vec<Step>,
    pub criteria: Vec<Criterion>,
    pub streams: Vec<TemplateStream>,
    pub records: Vec<TemplateRecord>,
    pub prompts: Vec<Prompt>,
    pub initialize: Option<Action<()>>,
    pub cleanup: Option<Action<()>>,
    pub materialize: Option<Materializer>,
}

/// The author type a template was declared for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TemplateKind(TypeId);

/// A template's parameters: explicit values, or the fields of a parameter message with their defaults.
#[derive(Default)]
pub struct TemplateParameters(Vec<Parameter>, Option<String>);

/// A stream a template captures: one it produces, a plugin observer, or an already declared stream.
pub struct TemplateStream(Box<dyn FnOnce(&mut Composed) + Send>);

/// A record type a template writes.
pub struct TemplateRecord(Box<dyn FnOnce(&mut Composed) + Send>);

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
    registrations: Vec<Registration>,
    producers: Vec<Producer>,
    materialize: Option<Materializer>,
    errors: Vec<String>,
    pub(crate) records: Vec<crate::RecordContract>,
    pub(crate) prompts: Vec<crate::Prompt>,
    // Plugin Observers the Template Selects, by Plugin-Local Identifier.
    pub(crate) observers: Vec<String>,
    // Observers the Template Declares; the Plugin Registers Each Once.
    pub(crate) declared: Vec<PluginStream>,
}

// A Validated Template: Its Frozen Case Skeleton and the Handlers Behind Each Operation.
pub(crate) struct Parts {
    pub definition: TestCaseTemplate,
    pub case: TestCase,
    pub initialize: Option<Action<()>>,
    pub cleanup: Option<Action<()>>,
    pub steps: Vec<(String, Step)>,
    pub criteria: Vec<(String, Criterion)>,
    pub materialize: Option<Materializer>,
    pub registrations: Vec<Registration>,
    pub producers: Vec<Producer>,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl<H> From<H> for Step
where
    H: for<'a> AsyncFn(&'a Context) -> Result<()> + Send + Sync + 'static,
{
    fn from(handler: H) -> Self {
        Self::new("", handler)
    }
}

impl From<&Step> for Step {
    fn from(step: &Step) -> Self {
        step.clone()
    }
}

impl Step {
    pub fn new<H>(label: impl Into<String>, handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context) -> Result<()> + Send + Sync + 'static,
    {
        Self {
            id: code_name::<H>(false),
            label: label.into(),
            description: String::new(),
            handler: operation::action(handler),
            policy: None,
            repeatable: false,
            replay_safe: false,
        }
    }

    fn metadata(&self) -> Metadata {
        Metadata {
            identifier: self.id.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            ..Default::default()
        }
    }
}

impl Criterion {
    pub fn new<H>(label: impl Into<String>, handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context) -> Result<bool> + Send + Sync + 'static,
    {
        Self {
            id: code_name::<H>(false),
            label: label.into(),
            description: String::new(),
            handler: operation::action(handler),
            policy: None,
            replay_safe: false,
        }
    }

    fn metadata(&self) -> Metadata {
        Metadata {
            identifier: self.id.clone(),
            label: self.label.clone(),
            description: self.description.clone(),
            ..Default::default()
        }
    }
}

impl TemplateParameters {
    /// Each field of `T` becomes a parameter, its value in `defaults` the default.
    pub fn of<T: Message>(defaults: T) -> Self {
        match data::parameters(defaults) {
            Ok(parameters) => Self(parameters, None),
            Err(error) => Self(Vec::new(), Some(error.to_string())),
        }
    }
}

impl TemplateParameters {
    pub(crate) fn into_parameters(self) -> Result<Vec<Parameter>> {
        match self.1 {
            Some(error) => Err(Error::Invalid(error)),
            None => Ok(self.0),
        }
    }
}

impl<P: Into<Parameter>> FromIterator<P> for TemplateParameters {
    fn from_iter<I: IntoIterator<Item = P>>(parameters: I) -> Self {
        Self(parameters.into_iter().map(Into::into).collect(), None)
    }
}

impl<T: Message> From<Stream<T>> for TemplateStream {
    fn from(stream: Stream<T>) -> Self {
        Self(Box::new(move |template| {
            template.streams.push(stream.identifier.clone());
            template.producers.push((stream.identifier.clone(), T::name(), stream.registration()));
        }))
    }
}

impl TemplateStream {
    /// The stream of observer `T`, registered once however many templates declare it.
    pub fn observer<T: Observer + Default>() -> Self {
        Self::declared(T::identifier(), PluginStream::observer::<T>())
    }
    /// The stream of text observer `T` and its `<observer>.match` record.
    pub fn text_observer<T: TextObserver + Default>() -> Self {
        Self::declared(T::identifier(), PluginStream::text_observer::<T>())
    }
    pub fn binary_observer<T: BinaryObserver + Default>() -> Self {
        Self::declared(T::identifier(), PluginStream::binary_observer::<T>())
    }
    pub fn window_observer<T: WindowObserver + Default>() -> Self {
        Self::declared(T::identifier(), PluginStream::window_observer::<T>())
    }
    /// One of many streams sharing window observer type `T`.
    pub fn window_observer_as<T: WindowObserver>(
        identifier: impl Into<String>, label: impl Into<String>, create: impl Fn() -> T + Send + Sync + 'static,
    ) -> Self {
        let identifier = identifier.into();
        Self::declared(identifier.clone(), PluginStream::window_observer_as(identifier, label, create))
    }
    /// An already declared stream, subscribed without registering a second producer.
    pub fn external(identifier: impl Into<String>) -> Self {
        let identifier = identifier.into();
        Self(Box::new(move |template| {
            template.external_streams.insert(identifier.clone());
            template.streams.push(identifier);
        }))
    }
    fn declared(identifier: String, stream: PluginStream) -> Self {
        Self(Box::new(move |template| {
            template.observers.push(identifier.clone());
            template.streams.push(identifier);
            template.declared.push(stream);
        }))
    }
}

impl<T: Payload> From<Record<T>> for TemplateRecord {
    fn from(record: Record<T>) -> Self {
        Self(Box::new(move |template| {
            template
                .registrations
                .push(Box::new(|plugin, _, _| plugin.register(|registrar| registrar.register(plugin::Descriptor::<T::Message>::new()))));
            template.records.push(record.definition);
        }))
    }
}

impl Template {
    pub fn of<T: 'static>() -> Self {
        Self {
            kind: TemplateKind(TypeId::of::<T>()),
            id: code_name::<T>(true),
            label: crate::authoring::type_label::<T>(),
            description: String::new(),
            tags: Vec::new(),
            parameters: TemplateParameters::default(),
            parameter_groups: Vec::new(),
            execution_document: None,
            cycle_document: None,
            steps: Vec::new(),
            criteria: Vec::new(),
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
                    identifier: self.id.clone(),
                    label: self.label,
                    description: self.description,
                    ..Default::default()
                }),
                materialize: build_identifier(&self.id, "materialize", false),
                cleanup: Some(build_identifier(&self.id, "cleanup", false)),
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
            registrations: Vec::new(),
            producers: Vec::new(),
            materialize: self.materialize,
            errors: self.parameters.1.into_iter().collect(),
            records: Vec::new(),
            prompts: self.prompts.into_iter().map(Into::into).collect(),
            observers: Vec::new(),
            declared: Vec::new(),
        };
        for stream in self.streams {
            (stream.0)(&mut composed);
        }
        for record in self.records {
            (record.0)(&mut composed);
        }
        composed
    }
}

impl Composed {
    pub(crate) fn id(&self) -> &str {
        &self.definition.metadata.as_ref().expect("Template Metadata").identifier
    }

    pub(crate) fn bind(mut self, suite: &str) -> Self {
        if let Err(error) = validate_names([self.id()], "Template") {
            self.errors.push(error.to_string());
        }
        if let Err(error) = validate_names(
            self.steps
                .iter()
                .map(|step| step.id.as_str())
                .chain(self.criteria.iter().map(|criterion| criterion.id.as_str()))
                .chain(self.records.iter().filter_map(|record| record.metadata.as_ref().map(|metadata| metadata.identifier.as_str())))
                .chain(self.prompts.iter().filter_map(|prompt| prompt.metadata.as_ref().map(|metadata| metadata.identifier.as_str())))
                .chain(self.streams.iter().map(String::as_str)),
            "Template Member",
        ) {
            self.errors.push(error.to_string());
        }
        let local = self.id().to_owned();
        let identifier = build_identifier(suite, &local, false);
        self.definition.metadata.as_mut().expect("Template Metadata").identifier = identifier.clone();
        self.definition.materialize = build_identifier(&identifier, "materialize", false);
        self.definition.cleanup = Some(build_identifier(&identifier, "cleanup", false));
        for step in &mut self.steps {
            step.id = build_identifier(&identifier, &step.id, false);
        }
        for criterion in &mut self.criteria {
            criterion.id = build_identifier(&identifier, &criterion.id, false);
        }
        for record in &mut self.records {
            let metadata = record.metadata.as_mut().expect("Record Metadata");
            metadata.identifier = build_identifier(&identifier, &metadata.identifier, false);
        }
        for prompt in &mut self.prompts {
            let metadata = prompt.metadata.as_mut().expect("Prompt Metadata");
            metadata.identifier = build_identifier(&identifier, &metadata.identifier, false);
            prompt.template = identifier.clone();
        }
        if let Some(materialize) = self.materialize.take() {
            let identifier = identifier.clone();
            self.materialize = Some(Arc::new(move |mut case: TestCase, parameters: &HashMap<String, Value>| {
                for step in &mut case.steps {
                    if let Some(metadata) = &mut step.metadata {
                        metadata.identifier =
                            metadata.identifier.strip_prefix(&format!("{identifier}.")).unwrap_or(&metadata.identifier).into();
                    }
                }
                for criterion in &mut case.criteria {
                    if let Some(metadata) = &mut criterion.metadata {
                        metadata.identifier =
                            metadata.identifier.strip_prefix(&format!("{identifier}.")).unwrap_or(&metadata.identifier).into();
                    }
                }
                case = materialize(case, parameters)?;
                for step in &mut case.steps {
                    if let Some(metadata) = &mut step.metadata {
                        metadata.identifier = build_identifier(&identifier, &metadata.identifier, false);
                    }
                }
                for criterion in &mut case.criteria {
                    if let Some(metadata) = &mut criterion.metadata {
                        metadata.identifier = build_identifier(&identifier, &metadata.identifier, false);
                    }
                }
                Ok(case)
            }));
        }
        self
    }

    pub(crate) fn parts(mut self, plugin: &str) -> Result<Parts> {
        if !self.errors.is_empty() {
            return Err(Error::Invalid(self.errors.join("; ")));
        }
        let mut qualified = HashMap::new();
        for stream in &mut self.streams {
            if !self.external_streams.contains(stream) {
                let local = mem::replace(stream, plugin_member(plugin, stream));
                qualified.insert(local, stream.clone());
            }
        }
        for document in self.definition.execution_document.iter_mut().chain(&mut self.definition.cycle_document) {
            let mut message = document.transcode_to_dynamic();
            qualify_streams(&mut message, &qualified);
            *document = message.transcode_to().map_err(|error| Error::Invalid(format!("Qualify Document Streams: {error}")))?;
            if let Err(warning) = document.validate_card_identities() {
                tracing::warn!("{warning}");
            }
        }
        for (stream, _, _) in &mut self.producers {
            *stream = plugin_member(plugin, stream);
        }
        let identifier = self.definition.metadata.as_ref().expect("Template Metadata").identifier.clone();
        validate_names(
            self.steps
                .iter()
                .map(|step| step.id.as_str())
                .chain(self.criteria.iter().map(|criterion| criterion.id.as_str()))
                .chain(self.records.iter().filter_map(|record| record.metadata.as_ref().map(|metadata| metadata.identifier.as_str())))
                .chain(self.prompts.iter().filter_map(|prompt| prompt.metadata.as_ref().map(|metadata| metadata.identifier.as_str())))
                .chain(self.streams.iter().map(String::as_str)),
            "Template Member",
        )?;
        validate_names(self.steps.iter().map(|step| step.id.as_str()), "Step")?;
        validate_names(self.criteria.iter().map(|criterion| criterion.id.as_str()), "Criterion")?;
        validate_names(
            self.definition
                .parameters
                .iter()
                .map(|parameter| parameter.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str())),
            "Parameter",
        )?;
        validate_names(self.definition.parameter_groups.iter().map(|group| group.identifier.as_str()), "Parameter Group")?;
        validate_names(self.streams.iter().map(String::as_str), "Execution Stream")?;
        let mut case = TestCase {
            streams: self.streams,
            ..Default::default()
        };
        let mut steps = Vec::new();
        for step in self.steps {
            let operation = step.id.clone();
            case.steps.push(model::Step {
                metadata: Some(step.metadata()),
                operation: operation.clone(),
                repeatable: step.repeatable,
            });
            steps.push((operation, step));
        }
        let mut criteria = Vec::new();
        for criterion in self.criteria {
            let operation = criterion.id.clone();
            case.criteria.push(model::Criterion {
                metadata: Some(criterion.metadata()),
                operation: operation.clone(),
            });
            criteria.push((operation, criterion));
        }
        // Declare the Procedure on the Template So Catalogs Show It Before Materialization.
        self.definition.steps = case.steps.clone();
        if self.initialize.is_none() && !case.streams.is_empty() {
            self.initialize = Some(operation::action(async |_: &Context| Ok(())));
        }
        if self.initialize.is_some() {
            self.definition.initialize = Some(build_identifier(&identifier, "initialize", false));
        }
        Ok(Parts {
            definition: self.definition,
            case,
            initialize: self.initialize,
            cleanup: self.cleanup,
            steps,
            criteria,
            materialize: self.materialize,
            registrations: self.registrations,
            producers: self.producers,
        })
    }

    // Templates Declaring the Same Plugin Stream Share Its First Registration.
    pub(crate) fn register(
        self, root: &str, mut plugin: plugin::Plugin, executions: Executions, streams: &mut HashMap<String, String>,
    ) -> Result<(TestCaseTemplate, plugin::Plugin)> {
        let Parts {
            definition,
            case,
            initialize,
            cleanup,
            steps,
            criteria,
            materialize,
            registrations,
            producers,
        } = self.parts(root)?;
        let identifier = definition.metadata.as_ref().expect("Template Metadata").identifier.clone();
        for (operation, step) in steps {
            let store = executions.clone();
            let template = identifier.clone();
            let handler = operation::wire(
                operation.clone(),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<StepsExecuteRequest>| {
                    let context = Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &template)?;
                    let present = context.test_case()?.steps.iter().any(|step| {
                        step.metadata.as_ref().is_some_and(|metadata| metadata.identifier == request.step) && step.operation == operation
                    });
                    if !present {
                        return Err(Error::Invalid("Step Does Not Match the Frozen Test Case".into()));
                    }
                    crate::inputs::prepare(&context).await?;
                    step.handler.execute(&context).await?;
                    Ok(Wire(StepsExecuteResponse {}))
                },
            );
            let handler = operation::declared(handler, step.policy, step.replay_safe);
            plugin = plugin.register(|registrar| registrar.register(handler))?;
        }
        for (operation, criterion) in criteria {
            let store = executions.clone();
            let template = identifier.clone();
            let (policy, replay_safe) = (criterion.policy.clone(), criterion.replay_safe);
            plugin = plugin.register(|registrar| {
                registrar.register(operation::declared(
                    operation::wire(
                        operation.clone(),
                        Visibility::Protected,
                        async move |transport: &plugin::Context, Wire(request): Wire<CriteriaEvaluateRequest>| {
                            let context =
                                Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &template)?;
                            let present = context.test_case()?.criteria.iter().any(|criterion| {
                                criterion.metadata.as_ref().is_some_and(|metadata| metadata.identifier == request.criterion)
                                    && criterion.operation == operation
                            });
                            if !present {
                                return Err(Error::Invalid("Criterion Does Not Match the Frozen Test Case".into()));
                            }
                            crate::inputs::prepare(&context).await?;
                            let passed = criterion.handler.execute(&context).await?;
                            Ok(Wire(CriteriaEvaluateResponse { passed }))
                        },
                    ),
                    policy,
                    replay_safe,
                ))
            })?;
        }
        let allowed_steps = case.steps.iter().map(|step| step.operation.clone()).collect::<HashSet<_>>();
        let allowed_criteria = case.criteria.iter().map(|criterion| criterion.operation.clone()).collect::<HashSet<_>>();
        let allowed_streams = case.streams.iter().cloned().collect::<HashSet<_>>();
        let template = identifier.clone();
        plugin = plugin.register(|registrar| {
            registrar.register(operation::wire(
                definition.materialize.clone(),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<TestCasesMaterializeRequest>| {
                    if transport.scope().is_ok() {
                        return Err(Error::Invalid("Materialization Requires an Empty Execution Scope".into()));
                    }
                    if request.template != template {
                        return Err(Error::Invalid("Materialization Names a Different Template".into()));
                    }
                    let mut case = case.clone();
                    case.parameters = request.parameters.clone();
                    if let Some(materialize) = &materialize {
                        case = materialize(case, &request.parameters)?;
                    }
                    if case.parameters != request.parameters {
                        return Err(Error::Invalid("Materialization Cannot Change Resolved Parameters".into()));
                    }
                    if case.steps.iter().any(|step| step.metadata.is_none())
                        || case.criteria.iter().any(|criterion| criterion.metadata.is_none())
                    {
                        return Err(Error::Invalid("Materialized Steps and Criteria Require Metadata".into()));
                    }
                    validate_names(
                        case.steps.iter().filter_map(|step| step.metadata.as_ref().map(|metadata| metadata.identifier.as_str())),
                        "Step",
                    )?;
                    validate_names(
                        case.criteria
                            .iter()
                            .filter_map(|criterion| criterion.metadata.as_ref().map(|metadata| metadata.identifier.as_str())),
                        "Criterion",
                    )?;
                    if case.steps.iter().any(|step| !allowed_steps.contains(&step.operation))
                        || case.criteria.iter().any(|criterion| !allowed_criteria.contains(&criterion.operation))
                        || case.streams.iter().any(|stream| !allowed_streams.contains(stream))
                    {
                        return Err(Error::Invalid("Materialization References an Undeclared Operation or Stream".into()));
                    }
                    Ok(Wire(TestCasesMaterializeResponse { test_case: Some(case) }))
                },
            ))
        })?;
        if let Some(initialize) = initialize {
            let operation = build_identifier(&identifier, "initialize", false);
            let store = executions.clone();
            let template = identifier.clone();
            plugin = plugin.register(|registrar| {
                registrar.register(operation::wire(
                    operation,
                    Visibility::Protected,
                    async move |transport: &plugin::Context, Wire(request): Wire<ExecutionsInitializeRequest>| {
                        let context =
                            Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &template)?;
                        crate::inputs::prepare(&context).await?;
                        initialize.execute(&context).await?;
                        Ok(Wire(ExecutionsInitializeResponse {}))
                    },
                ))
            })?;
        }
        // Always Expose Cleanup So Even a Template Without a User Hook Releases Its Store.
        let template = identifier;
        let store = executions.clone();
        plugin = plugin.register(|registrar| {
            registrar.register(operation::wire(
                definition.cleanup.clone().expect("SDK Cleanup Operation"),
                Visibility::Protected,
                async move |transport: &plugin::Context, Wire(request): Wire<ExecutionsCleanupRequest>| {
                    let context = Context::execution(transport, &store, &request.execution, request.test_case, request.origin, &template)?;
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
        for register in registrations {
            plugin = register(plugin, executions.clone(), root)?;
        }
        let mut declared = HashMap::new();
        for (stream, row, register) in producers {
            match streams.get(&stream) {
                Some(shared) if *shared != row => {
                    return Err(Error::Invalid(format!("Declare Stream {stream}: Share One Row Message Across Templates")));
                }
                Some(_) => {}
                None => plugin = register(plugin, executions.clone(), root)?,
            }
            declared.insert(stream, row);
        }
        streams.extend(declared);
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

/// Qualify Stream Field References Naming a Local Template Stream, as Python's Template Binding Does.
fn qualify_streams(message: &mut DynamicMessage, qualified: &HashMap<String, String>) {
    if message.descriptor().full_name() == "dokime.model.v1.DataExpression"
        && message.has_field_by_name("stream")
        && let Some(prost_reflect::Value::Message(reference)) = message.get_field_by_name_mut("stream")
        && let Some(prost_reflect::Value::String(identifier)) = reference.get_field_by_name_mut("identifier")
        && let Some(stream) = qualified.get(identifier.as_str())
    {
        identifier.clone_from(stream);
    }
    for (_, value) in message.fields_mut() {
        let children: Vec<&mut prost_reflect::Value> = match value {
            prost_reflect::Value::List(values) => values.iter_mut().collect(),
            prost_reflect::Value::Map(values) => values.values_mut().collect(),
            value => vec![value],
        };
        for child in children {
            if let prost_reflect::Value::Message(child) = child {
                qualify_streams(child, qualified);
            }
        }
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::Template;
    use crate::parameters::{Count, Flag, Number, Numbers, Sweep};
    use crate::{Parameter, parameter_expansion, parameter_expression, value};

    #[test]
    fn parameter_values_preserve_types_expansion_and_bounds() {
        let parameters: [Parameter; 5] = [
            Number {
                unit: "V".into(),
                default: Some(230.0),
                min: Some(0.0),
                max: Some(300.0),
                ..Number::new("voltage", "Voltage")
            }
            .into(),
            Count {
                default: Some(u64::MAX),
                ..Count::new("samples", "Samples")
            }
            .into(),
            Flag {
                default: Some(true),
                ..Flag::new("enabled", "Enabled")
            }
            .into(),
            Sweep {
                values: vec![80.0, 100.0],
                ..Sweep::new("loads", "Loads")
            }
            .into(),
            Numbers {
                values: vec![10.0, 20.0],
                min_items: Some(1),
                max_items: Some(8),
                ..Numbers::new("ladder", "Ladder")
            }
            .into(),
        ];
        let template = Template {
            id: "builders.test".into(),
            label: "Builders".into(),
            parameters: parameters.into_iter().collect(),
            ..Template::of::<()>()
        };
        let parts = template.compose().parts("builders").unwrap();
        let values = parts.definition.parameters;
        assert_eq!((values[0].min, values[0].max), (Some(0.0), Some(300.0)));
        let literal = |index: usize| match values[index].expression.as_ref().unwrap().kind.as_ref().unwrap() {
            parameter_expression::Kind::Literal(value) => value.kind.clone().unwrap(),
            _ => panic!("Expected a Literal"),
        };
        assert_eq!(literal(0), value::Kind::Number(230.0));
        assert_eq!(literal(1), value::Kind::UnsignedInteger(u64::MAX));
        assert_eq!(literal(2), value::Kind::Boolean(true));
        assert!(matches!(values[3].expansion.as_ref().unwrap().kind, Some(parameter_expansion::Kind::Cartesian(true))));
        let Some(parameter_expression::Kind::Array(array)) = values[3].expression.as_ref().unwrap().kind.as_ref() else {
            panic!("Expected a Sweep");
        };
        assert_eq!(array.values.len(), 2);
        let value::Kind::List(list) = literal(4) else {
            panic!("Expected a List");
        };
        assert_eq!(list.values[1].kind, Some(value::Kind::Number(20.0)));
        assert_eq!((values[4].min_items, values[4].max_items), (Some(1), Some(8)));
    }
}
