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
    mem,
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
    Context, Error, Message, OperationPolicy, Result,
    authoring::{build_identifier, code_name, plugin_member},
    context::Executions,
    data,
    message::Wire,
    operation::{self, Action},
    plugin::Prompt,
    rows::{Named, RecordType, Stream, StreamType},
    stream::{ObserverType, Producer, Registration},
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
    /// The observers this template samples; their streams and records come with them.
    pub observers: Vec<ObserverType>,
    /// The streams it captures that none of its observers feeds.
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

/// A template's parameters: explicit values, or the fields of a parameter message with their defaults.
#[derive(Default)]
pub struct TemplateParameters(Vec<Parameter>, Option<String>);

/// A stream a template captures: one it feeds, one its plugin declares, or another plugin's.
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
    // Streams the Plugin Must Declare, by Plugin-Local Identifier.
    pub(crate) plugin_streams: Vec<String>,
    producers: Vec<Producer>,
    materialize: Option<Materializer>,
    errors: Vec<String>,
    pub(crate) records: Vec<RecordType>,
    pub(crate) prompts: Vec<crate::Prompt>,
    // Observers the Template Lists; the Plugin Registers Each Once.
    pub(crate) observers: Vec<ObserverType>,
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
    pub producers: Vec<(StreamType, Registration)>,
}

/* === Enums === */

enum Captured {
    Fed(Producer),
    Plugin(String),
    External(String),
}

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

impl From<Producer> for TemplateStream {
    fn from(producer: Producer) -> Self {
        Self(Captured::Fed(producer))
    }
}

/// A stream another part of the plugin feeds.
impl<T: Stream> From<Named<T>> for TemplateStream {
    fn from(stream: Named<T>) -> Self {
        Self(Captured::Plugin(stream.identifier().into()))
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
            plugin_streams: Vec::new(),
            producers: Vec::new(),
            materialize: self.materialize,
            errors: self.parameters.1.into_iter().collect(),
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
                Captured::Plugin(identifier) => {
                    composed.plugin_streams.push(identifier.clone());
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
                .chain(self.records.iter().map(RecordType::identifier))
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
            record.rename(|local| build_identifier(&identifier, local, false));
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

    /// `records` Maps the Plugin's Own Records to Their Full Names; Documents May Read Them Beside the Template's.
    pub(crate) fn parts(mut self, plugin: &str, records: &HashMap<String, String>) -> Result<Parts> {
        if !self.errors.is_empty() {
            return Err(Error::Invalid(self.errors.join("; ")));
        }
        let template = build_identifier(self.id(), "", false);
        let mut recorded = records.clone();
        for record in self.records.iter().map(RecordType::identifier) {
            // A Record the Plugin Also Writes Is the Plugin's, as in Context::record.
            recorded.entry(record.strip_prefix(&template).unwrap_or(record).into()).or_insert_with(|| record.into());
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
            qualify(&mut message, &qualified, &recorded);
            *document = message.transcode_to().map_err(|error| Error::Invalid(format!("Qualify Document References: {error}")))?;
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
                .map(|step| step.id.as_str())
                .chain(self.criteria.iter().map(|criterion| criterion.id.as_str()))
                .chain(self.records.iter().map(RecordType::identifier))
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
            producers,
        })
    }

    // Templates Declaring the Same Plugin Stream Share Its First Registration.
    pub(crate) fn register(
        self, root: &str, mut plugin: plugin::Plugin, executions: Executions, streams: &mut BTreeMap<String, StreamType>,
    ) -> Result<(TestCaseTemplate, plugin::Plugin)> {
        let Parts {
            definition,
            case,
            initialize,
            cleanup,
            steps,
            criteria,
            materialize,
            producers,
        } = self.parts(root, &executions.records)?;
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

/// Give Every Stream and Record a Document Reads by Its Local Name the Name It Is Stored Under.
fn qualify(message: &mut DynamicMessage, streams: &HashMap<String, String>, records: &HashMap<String, String>) {
    let kind = message.descriptor().full_name().to_owned();
    for (field, value) in message.fields_mut() {
        let names = match (kind.as_str(), field.name()) {
            ("dokime.model.v1.DataExpression", "stream") => Some((streams, "identifier")),
            ("dokime.model.v1.DataExpression", "record") => Some((records, "identifier")),
            ("dokime.model.v1.TransformExpression", "at") => Some((records, "record_type")),
            ("dokime.model.v1.TransformExpression", "time_between") | ("dokime.model.v1.Plot", "marker_records") => Some((records, "")),
            _ => None,
        };
        let children: Vec<&mut prost_reflect::Value> = match value {
            prost_reflect::Value::List(values) => values.iter_mut().collect(),
            prost_reflect::Value::Map(values) => values.values_mut().collect(),
            value => vec![value],
        };
        for child in children {
            if let prost_reflect::Value::Message(child) = child {
                if let Some((names, name)) = names
                    && let Some(prost_reflect::Value::String(local)) = child.get_field_by_name_mut(name)
                {
                    rename(local, names);
                }
                qualify(child, streams, records);
            } else if let (Some((names, "")), prost_reflect::Value::String(local)) = (names, child) {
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

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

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
        let parts = template.compose().parts("builders", &HashMap::new()).unwrap();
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
