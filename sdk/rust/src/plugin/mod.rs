/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin

/* === Modules === */


#[rustfmt::skip]
#[allow(dead_code, reason = "The Shared Generator Emits the Complete Internal Host Transport")]
mod host;
#[rustfmt::skip]
mod types;

/* === Re-Exports === */

pub use crate::follow::{BinaryObserver, Bytes, Line, LogMatch, TextObserver};
pub use crate::operation::Handler;
pub use crate::prompt::{Prompt, Question};
pub use crate::record::Record;
pub use crate::stream::{Observer, Producer, Sampling, Stream, WindowObserver};
pub use crate::suite::Suite;
pub use crate::template::{Criterion, Materializer, Step, Template, TemplateParameters, TemplateRecord, TemplateStream};
pub use ::harmos::plugin::{Collection, CollectionOutput, Publisher, Window};
pub use types::*;
include!("host_exports.rs");

/* === Imports === */

// Standard Library Imports
use std::{
    any::{Any, TypeId},
    collections::{HashMap, HashSet},
    env, error,
    marker::PhantomData,
    mem,
    sync::Arc,
};

// Third Party Imports
use ::harmos::{Visibility, plugin as native};
use tokio::{runtime::Builder, signal};

// Local Imports
use crate::SecretDeclaration;
use crate::SecretsDeclarations;
use crate::SettingsDeclarations;
use crate::context::{self, Executions};
use crate::message::Wire;
use crate::operation::{self, Operation};
use crate::operations;
use crate::pages::Page;
use crate::requests::Request;
use crate::resource::{Resource, Resources};
use crate::stream::{self, Sampler};
use crate::sync::SyncStore;
use crate::template::validate_names;
use crate::testing::Selected;
pub use crate::traceability::Traceability;
use crate::{Declarations, Error, Lane, Message, Metadata, Payload, RecordContract, Result, Value};
use crate::{PromptDefinitions, RecordContracts, Suites};
use crate::{Setting, SettingDeclaration};
use crate::{authoring, client, configuration, follow};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// Maps a Handler's Application Error to an Operation Error, or Leaves It to the Default Mapping.
pub type FailureMapper = Arc<dyn Fn(&(dyn error::Error + 'static)) -> Option<Error> + Send + Sync>;

type DependencyRegistration = Box<dyn FnOnce(&mut native::Registrar<'_>) -> ::harmos::Result<()> + Send>;

/* === Structs === */

struct Finalize(Executions);

/// A product plugin; compose it with `..Plugin::of::<T>(version)`. Composition is inert until declaration validation or serve.
pub struct Plugin {
    pub id: String,
    pub label: String,
    pub description: String,
    pub tags: Vec<String>,
    pub attributes: HashMap<String, Value>,
    pub version: String,
    pub state: State,
    pub failure: Option<FailureMapper>,
    pub initialize: Option<Lifecycle>,
    pub finalize: Option<Lifecycle>,
    pub suites: Vec<Suite>,
    pub operations: Vec<Operation>,
    pub records: Vec<PluginRecord>,
    pub streams: Vec<PluginStream>,
    pub lanes: Vec<Lane>,
    pub resources: Vec<PluginResource>,
    pub settings: Vec<Setting>,
    pub secrets: Vec<SecretDeclaration>,
    /// The shared store this plugin offers, through which hosts sync sealed executions.
    pub store: Option<SyncStore>,
    /// The settings page this plugin composes for itself, in place of the generic settings list.
    pub page: Option<Page>,
    /// The entries this plugin contributes to every execution's traceability.
    pub traceability: Option<Traceability>,
}

/// Plugin-lived state shared with every operation.
pub struct State(Arc<dyn Any + Send + Sync>);

/// A plugin initialize or finalize hook.
pub struct Lifecycle(Box<dyn FnOnce(&'static str) -> stream::Registration + Send>);

/// A record type the plugin writes outside templates.
pub struct PluginRecord(Box<dyn FnOnce(Assembled) -> Assembled + Send>);

/// A plugin stream: a typed stream, a collection or an observer.
pub struct PluginStream {
    // An Observer's Local Stream and Type, So Templates Sharing It Register It Once.
    observer: Option<(String, TypeId)>,
    apply: Box<dyn FnOnce(Assembled) -> Assembled + Send>,
}

/// A plugin-lived resource type.
pub struct PluginResource(Box<dyn FnOnce(Assembled) -> Assembled + Send>);

// A Plugin Whose Composed Values Are Assembled Into Registrations.
pub(crate) struct Assembled {
    assembly: Assembly,
}

struct Assembly {
    identifier: String,
    metadata: Metadata,
    version: String,
    state: Arc<dyn Any + Send + Sync>,
    failure: Option<FailureMapper>,
    requirements: Vec<&'static str>,
    samplers: Vec<Sampler>,
    observed: HashMap<String, TypeId>,
    follows: follow::Retired,
    collections: bool,
    dependencies: Vec<DependencyRegistration>,
    suites: Vec<crate::suite::Bound>,
    records: Vec<RecordContract>,
    settings: Vec<SettingDeclaration>,
    resources: Resources,
    secrets: Vec<SecretDeclaration>,
    lanes: Vec<Lane>,
    registrations: Vec<stream::Registration>,
    errors: Vec<String>,
    initialize: stream::Registration,
    finalize: stream::Registration,
}

/// Product Registration Context for Generated Host Dependencies.
pub struct Registrar<'a> {
    dependencies: &'a mut Vec<DependencyRegistration>,
    requirements: &'a mut Vec<&'static str>,
}

pub struct Dependency<T>(PhantomData<fn() -> T>);

/* === Enums === */

/* === Traits === */

pub trait Registration {
    fn register(self, registrar: &mut Registrar<'_>) -> Result<()>;
}

/* === Implementations === */

impl Registrar<'_> {
    pub fn register<T: Registration>(&mut self, item: T) -> Result<()> {
        item.register(self)
    }
}

impl<T> Dependency<T> {
    pub fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T> Default for Dependency<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Request> Registration for Dependency<T> {
    fn register(self, registrar: &mut Registrar<'_>) -> Result<()> {
        if !registrar.requirements.contains(&T::ID) {
            registrar.requirements.push(T::ID);
            registrar.dependencies.push(Box::new(|registrar| registrar.register(native::Dependency::<Wire<T>>::new())));
        }
        Ok(())
    }
}

impl Drop for Finalize {
    fn drop(&mut self) {
        context::clear(&self.0).expect("Finalize Plugin Resources");
    }
}

impl Assembled {
    pub(crate) fn registration_identifier(&self) -> &str {
        &self.assembly.identifier
    }

    pub(crate) fn template_bindings(&self) -> Vec<(TypeId, String, String)> {
        self.assembly
            .suites
            .iter()
            .flat_map(|suite| {
                let identifier = suite.definition.metadata.as_ref().expect("Suite Metadata").identifier.clone();
                suite.templates.iter().map(move |template| (template.marker, identifier.clone(), template.id().into()))
            })
            .collect()
    }

    fn new(metadata: Metadata, version: String) -> Self {
        let mut errors = Vec::new();
        if metadata.label.trim().is_empty() {
            errors.push(format!("Declare Plugin {}: Give It a Label", metadata.identifier));
        }
        Self {
            assembly: Assembly {
                identifier: metadata.identifier.clone(),
                metadata,
                version,
                state: Arc::new(()),
                failure: None,
                requirements: Vec::new(),
                samplers: Vec::new(),
                observed: HashMap::new(),
                follows: follow::Retired::default(),
                collections: false,
                dependencies: Vec::new(),
                suites: Vec::new(),
                records: Vec::new(),
                settings: Vec::new(),
                resources: Resources::default(),
                secrets: Vec::new(),
                lanes: Vec::new(),
                registrations: Vec::new(),
                errors,
                initialize: lifecycle("initialize", async |_| Ok(())),
                finalize: lifecycle("finalize", async |_| Ok(())),
            },
        }
    }
}

impl Assembled {
    fn lifecycles(mut self, initialize: Option<Lifecycle>, finalize: Option<Lifecycle>) -> Self {
        if let Some(initialize) = initialize {
            self.assembly.initialize = (initialize.0)("initialize");
        }
        if let Some(finalize) = finalize {
            self.assembly.finalize = (finalize.0)("finalize");
        }
        self
    }
}

impl Assembled {
    fn with_requirements(mut self) -> Self {
        if !self.assembly.requirements.is_empty() {
            return self;
        }
        let mut registrar = Registrar {
            dependencies: &mut self.assembly.dependencies,
            requirements: &mut self.assembly.requirements,
        };
        for dependency in HostOperation::ALL {
            if let Err(error) = registrar.register(dependency) {
                self.assembly.errors.push(error.to_string());
            }
        }
        self
    }

    fn record<T: Payload>(mut self, record: Record<T>) -> Self {
        self.assembly.records.push(record.definition);
        self.assembly.dependencies.push(Box::new(|registrar| registrar.register(native::Descriptor::<T::Message>::new())));
        self
    }
    // Register the Observers the Suite's Templates Declare, Once Each, Beside the Plugin's Own.
    fn suite(mut self, suite: Suite) -> Self {
        let mut bound = suite.bind();
        let declared = bound.templates.iter_mut().flat_map(|template| mem::take(&mut template.declared)).collect::<Vec<_>>();
        self.assembly.suites.push(bound);
        declared.into_iter().fold(self, Assembled::stream_declaration)
    }
    fn stream_declaration(mut self, stream: PluginStream) -> Self {
        if let Some((identifier, kind)) = stream.observer {
            match self.assembly.observed.insert(identifier.clone(), kind) {
                Some(existing) if existing == kind => return self,
                Some(_) => {
                    self.assembly.errors.push(format!("Declare Observer {identifier}: Give Each Stream a Unique Identifier"));
                    return self;
                }
                None => {}
            }
        }
        (stream.apply)(self)
    }
    fn lane(mut self, lane: Lane) -> Self {
        self.assembly.lanes.push(lane);
        self
    }
    fn operation(mut self, operation: Operation) -> Self {
        match operation.registration() {
            Ok(registration) => self.assembly.registrations.push(registration),
            Err(error) => self.assembly.errors.push(error.to_string()),
        }
        self
    }
    fn resource<T: Resource>(mut self) -> Self {
        if let Err(error) = self.assembly.resources.register::<T>() {
            self.assembly.errors.push(error.to_string());
        }
        self
    }
    fn setting(mut self, setting: SettingDeclaration) -> Self {
        self.assembly.settings.push(setting);
        self
    }
    /// Declare a Secret Read by Its Identifier; Its `default` Is Stored When the Host Registers the Plugin While Secret Storage Lacks It.
    fn secret(mut self, secret: SecretDeclaration) -> Self {
        self.assembly.secrets.push(secret);
        self
    }
    fn stream<T: Message>(mut self, stream: Stream<T>) -> Self {
        self.assembly.registrations.push(stream.registration());
        self
    }
    /// Feed Several Streams From One Measurement per Tick, Only While One of Them Has a Listener.
    fn collection(mut self, collection: Collection) -> Self {
        self.assembly.collections = true;
        self.assembly.registrations.push(Box::new(move |plugin, _, _| plugin.register(|registrar| registrar.register(collection))));
        self
    }
    /// Register Observer Type `T`; Templates Select Its Stream With `uses_observer::<T>()`.
    fn observer<T: Observer + Default>(self) -> Self {
        self.declare(stream::observer(T::identifier(), stream::label::<T>(), T::default))
    }
    /// Register Text Observer Type `T` and Its `<observer>.match` Record; Templates Select Its Stream With `uses_observer::<T>()`.
    fn text_observer<T: TextObserver + Default>(self) -> Self {
        let declared = follow::text_observer::<T>(&self.assembly.follows);
        self.record(T::matches()).declare(declared)
    }
    /// Register Binary Observer Type `T`; Templates Select Its Stream With `uses_observer::<T>()`.
    fn binary_observer<T: BinaryObserver + Default>(self) -> Self {
        let declared = follow::binary_observer::<T>(&self.assembly.follows);
        self.declare(declared)
    }
    /// Register Window Observer Type `T`; Templates Select Its Stream With `uses_observer::<T>()`.
    fn window_observer<T: WindowObserver + Default>(self) -> Self {
        self.window_observer_as(T::identifier(), stream::label::<T>(), T::default)
    }
    /// Register One of Many Streams Sharing Window Observer Type `T`, Like Python's Observer Classes Built per Stream.
    ///
    /// Templates select each with `uses_stream` and its qualified identifier.
    fn window_observer_as<T: WindowObserver>(
        self, identifier: impl Into<String>, label: impl Into<String>, create: impl Fn() -> T + Send + Sync + 'static,
    ) -> Self {
        self.declare(stream::window_observer(identifier.into(), label.into(), create))
    }
    fn declare(mut self, declared: Result<(Sampler, stream::Registration)>) -> Self {
        match declared {
            Ok((sampler, registration)) => {
                self.assembly.samplers.push(sampler);
                self.assembly.registrations.push(registration);
            }
            Err(error) => self.assembly.errors.push(error.to_string()),
        }
        self
    }
    // Select One Template and What an In-Process Host Needs to Run It.
    pub(crate) fn into_testing(self, template: &str) -> Result<Selected> {
        let this = self.with_requirements();
        this.select_testing(template)
    }

    fn select_testing(mut self, template: &str) -> Result<Selected> {
        if !self.assembly.errors.is_empty() {
            return Err(Error::Invalid(self.assembly.errors.join("; ")));
        }
        self.selected_observers()?;
        let mut selected = Vec::new();
        for suite in self.assembly.suites {
            selected.extend(suite.templates.into_iter().filter(|candidate| candidate.id() == template));
        }
        if selected.len() != 1 {
            return Err(Error::Invalid(format!("Test Template: Declare Exactly One Template {template}")));
        }
        let template = selected.remove(0);
        let prompts = template.prompts.clone();
        let template = template.parts(&self.assembly.identifier)?;
        let mut samplers = self.assembly.samplers;
        for sampler in &mut samplers {
            sampler.stream = authoring::plugin_member(&self.assembly.identifier, &sampler.stream);
        }
        let needs_collection = template.case.streams.iter().any(|stream| !samplers.iter().any(|sampler| &sampler.stream == stream));
        if self.assembly.collections && needs_collection {
            return Err(Error::Invalid(
                "Test Collection Streams: Register the Plugin With a Product Host to Use Library-Owned Windows".into(),
            ));
        }
        Ok(Selected {
            records: bind_records(&self.assembly.identifier, &mut self.assembly.records),
            plugin: self.assembly.identifier,
            template,
            prompts,
            requirements: self.assembly.requirements,
            state: self.assembly.state,
            samplers,
        })
    }

    // Finish Composition Without Opening a Socket or Running Author Callbacks.
    pub(crate) fn into_harmos(self) -> Result<native::Plugin> {
        self.with_requirements().assemble()
    }

    /// Refuse a Template Selecting an Observer the Plugin Does Not Register, as Python Does.
    fn selected_observers(&self) -> Result<()> {
        let member = |local: &str| authoring::plugin_member(&self.assembly.identifier, local);
        let declared = self.assembly.samplers.iter().map(|sampler| member(&sampler.stream)).collect::<HashSet<_>>();
        let templates = self.assembly.suites.iter().flat_map(|suite| &suite.templates);
        match templates.flat_map(|template| &template.observers).find(|local| !declared.contains(&member(local))) {
            Some(missing) => Err(Error::Invalid(format!("Use Observer {missing}: Declare It on the Plugin"))),
            None => Ok(()),
        }
    }

    fn assemble(self) -> Result<native::Plugin> {
        self.selected_observers()?;
        let Assembly {
            identifier,
            metadata,
            version,
            state,
            failure,
            requirements: _,
            samplers: _,
            observed: _,
            follows: _,
            collections: _,
            dependencies,
            suites,
            mut records,
            settings,
            resources,
            secrets,
            lanes,
            registrations,
            errors,
            initialize,
            finalize,
        } = self.assembly;
        if !errors.is_empty() {
            return Err(Error::Invalid(errors.join("; ")));
        }
        let mut inner = native::Plugin::new(&identifier, version).register(|registrar| {
            for dependency in dependencies {
                dependency(registrar)?;
            }
            Ok(())
        })?;
        if let Some(mapper) = failure {
            inner = inner.failure_mapper(move |error| mapper(error));
        }
        for lane in lanes {
            inner = inner.lane(lane);
        }
        let record_bindings = bind_records(&identifier, &mut records);
        let mut prompts = Vec::new();
        for suite in &suites {
            for template in &suite.templates {
                records.extend(template.records.iter().cloned());
                prompts.extend(template.prompts.iter().cloned());
            }
        }
        validate_names(
            suites.iter().filter_map(|suite| suite.definition.metadata.as_ref().map(|metadata| metadata.identifier.as_str())),
            "Suite",
        )?;
        validate_names(suites.iter().flat_map(|suite| suite.templates.iter().map(|template| template.id())), "Template")?;
        validate_names(
            records.iter().filter_map(|record| record.metadata.as_ref().map(|metadata| metadata.identifier.as_str())),
            "Record",
        )?;
        validate_names(
            prompts.iter().filter_map(|prompt| prompt.metadata.as_ref().map(|metadata| metadata.identifier.as_str())),
            "Prompt",
        )?;
        validate_names(settings.iter().map(|setting| setting.name.as_str()), "Setting")?;
        for prompt in &prompts {
            validate_names(
                prompt.fields.iter().map(|field| field.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str())),
                "Prompt Field",
            )?;
            validate_names(prompt.actions.iter().map(|action| action.identifier.as_str()), "Prompt Action")?;
        }
        validate_names(
            secrets.iter().map(|secret| secret.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str())),
            "Secret",
        )?;
        let invalid = |secret: &&SecretDeclaration| secret.default.as_deref().is_some_and(|value| value.is_empty() || value.contains('\0'));
        if let Some(secret) = secrets.iter().find(invalid) {
            let identifier = secret.metadata.as_ref().map_or("", |metadata| metadata.identifier.as_str());
            return Err(Error::Invalid(format!("Declare Secret {identifier}: Supply a Nonempty Default Without NUL, or None")));
        }
        let secret_names = secrets
            .iter()
            .filter_map(|secret| secret.metadata.as_ref().map(|metadata| metadata.identifier.clone()))
            .collect::<HashSet<_>>();
        inner = inner.register(|registrar| registrar.register(native::Contribution(Wire(metadata))))?;
        if !secrets.is_empty() {
            inner = inner.register(|registrar| registrar.register(native::Contribution(Wire(SecretsDeclarations { secrets }))))?;
        }
        let mut executions = Executions::new(state, secret_names);
        executions.resources = Arc::new(resources);
        executions.records = record_bindings;
        let mut definitions = Vec::new();
        let mut streams = HashMap::new();
        for mut suite in suites {
            for template in suite.templates {
                let (definition, registered) = template.register(&identifier, inner, executions.clone(), &mut streams)?;
                inner = registered;
                suite.definition.templates.push(definition);
            }
            definitions.push(suite.definition);
        }
        if !definitions.is_empty() {
            inner = crate::inputs::register(inner, &identifier, &mut definitions)?;
            inner = inner.register(|registrar| registrar.register(native::Contribution(Wire(Suites { suites: definitions }))))?;
        }
        if !records.is_empty() {
            inner = inner.register(|registrar| registrar.register(native::Contribution(Wire(RecordContracts { records }))))?;
        }
        if !prompts.is_empty() {
            inner = inner.register(|registrar| registrar.register(native::Contribution(Wire(PromptDefinitions { prompts }))))?;
        }
        if !settings.is_empty() {
            inner = inner.register(|registrar| registrar.register(SettingsDeclarations { values: settings }))?;
        }
        for register in registrations {
            inner = register(inner, executions.clone(), &identifier)?;
        }
        inner = initialize(inner, executions.clone(), &identifier)?;
        inner = finalize(inner, executions, &identifier)?;
        inner.declarations()?;
        Ok(inner)
    }
}

impl Plugin {
    pub fn of<T>(version: impl Into<String>) -> Self {
        Self {
            id: authoring::code_name::<T>(true),
            label: authoring::type_label::<T>(),
            description: String::new(),
            tags: Vec::new(),
            attributes: HashMap::new(),
            version: version.into(),
            state: State::default(),
            failure: None,
            initialize: None,
            finalize: None,
            suites: Vec::new(),
            operations: Vec::new(),
            records: Vec::new(),
            streams: Vec::new(),
            lanes: Vec::new(),
            resources: Vec::new(),
            settings: Vec::new(),
            secrets: Vec::new(),
            store: None,
            page: None,
            traceability: None,
        }
    }

    pub(crate) fn assemble(self) -> Assembled {
        let metadata = Metadata {
            identifier: self.id,
            label: self.label,
            description: self.description,
            tags: self.tags,
            attributes: self.attributes,
            ..Metadata::default()
        };
        let mut assembled = Assembled::new(metadata, self.version).lifecycles(self.initialize, self.finalize);
        assembled.assembly.state = self.state.0;
        assembled.assembly.failure = self.failure;
        for lane in self.lanes {
            assembled = assembled.lane(lane);
        }
        for record in self.records {
            assembled = (record.0)(assembled);
        }
        for resource in self.resources {
            assembled = (resource.0)(assembled);
        }
        for setting in self.settings {
            assembled = assembled.setting(setting.into());
        }
        for secret in self.secrets {
            assembled = assembled.secret(secret);
        }
        for stream in self.streams {
            assembled = assembled.stream_declaration(stream);
        }
        for operation in self.operations {
            assembled = assembled.operation(operation);
        }
        for suite in self.suites {
            assembled = assembled.suite(suite);
        }
        if let Some(store) = self.store {
            assembled
                .assembly
                .registrations
                .push(Box::new(move |inner, executions, identifier| store.register(identifier, executions, inner)));
        }
        if let Some(traceability) = self.traceability {
            assembled
                .assembly
                .registrations
                .push(Box::new(move |inner, executions, identifier| traceability.register(inner, executions, identifier)));
        }
        if let Some(page) = self.page {
            assembled
                .assembly
                .registrations
                .push(Box::new(move |inner, executions, identifier| page.register(identifier, executions, inner)));
        }
        assembled
    }

    pub fn declarations(self) -> Result<Declarations> {
        self.assemble().into_harmos()?.declarations()
    }
    pub fn run(self) -> Result<()> {
        if env::var_os("HARMOS_HOST_ENDPOINT").is_some() || env::var_os("HARMOS_LAUNCH_TOKEN").is_some() {
            return self.assemble().into_harmos()?.run();
        }
        let values = configuration::load()?;
        let configured = env::var_os("DOKIME_REMOTE")
            .map(|value| !value.is_empty())
            .unwrap_or_else(|| values.get("DOKIME_REMOTE").is_some_and(|value| !value.is_empty()));
        let address = "127.0.0.1:0";
        // The Listener Owns Its Runtime; This Thread Only Connects and Waits for Shutdown.
        let runtime = Builder::new_current_thread().enable_all().build()?;
        if !configured {
            return runtime.block_on(async move {
                let mut listener = self.assemble().into_harmos()?.remote().start(address).await?;
                signal::ctrl_c().await?;
                listener.close().await?;
                Ok(())
            });
        }
        let remote = configuration::resolve("DOKIME_REMOTE", None, &values)?;
        runtime.block_on(async move {
            let client = client::connect_with(client::ConnectionSettings {
                target: Some(remote),
                ..Default::default()
            })
            .await?;
            let options = client::PluginRegisterOptions { address: Some(address.into()) };
            let result = async {
                client.plugins().register_with(self, options).await?;
                signal::ctrl_c().await?;
                Ok(())
            }
            .await;
            let closed = client.close().await;
            match (result, closed) {
                (Err(error), Err(cleanup)) => {
                    Err(Error::Invalid(format!("Run Plugin: Resolve the Run and Cleanup Failures: {error:?}; {cleanup:?}")))
                }
                (result, Ok(())) => result,
                (Ok(()), closed) => closed,
            }
        })
    }
}

impl State {
    pub fn new<T: Send + Sync + 'static>(state: T) -> Self {
        Self(Arc::new(state))
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new(())
    }
}

impl Lifecycle {
    pub fn new<H>(handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a operations::Context) -> Result<()> + Send + Sync + 'static,
    {
        Self(Box::new(move |name| lifecycle(name, handler)))
    }
}

impl<T: Payload> From<Record<T>> for PluginRecord {
    fn from(record: Record<T>) -> Self {
        Self(Box::new(move |plugin| plugin.record(record)))
    }
}

impl<T: Message> From<Stream<T>> for PluginStream {
    fn from(stream: Stream<T>) -> Self {
        Self::new(None, move |plugin| plugin.stream(stream))
    }
}

impl From<Collection> for PluginStream {
    /// Feed several streams from one measurement per tick, only while one of them has a listener.
    fn from(collection: Collection) -> Self {
        Self::new(None, move |plugin| plugin.collection(collection))
    }
}

impl PluginStream {
    /// Observer type `T` for a stream no template declares; a template declares its own with `TemplateStream::observer::<T>()`.
    pub fn observer<T: Observer + Default>() -> Self {
        Self::new(Some(Self::key::<T>(T::identifier())), Assembled::observer::<T>)
    }
    /// Text observer type `T` and its `<observer>.match` record.
    pub fn text_observer<T: TextObserver + Default>() -> Self {
        Self::new(Some(Self::key::<T>(T::identifier())), Assembled::text_observer::<T>)
    }
    pub fn binary_observer<T: BinaryObserver + Default>() -> Self {
        Self::new(Some(Self::key::<T>(T::identifier())), Assembled::binary_observer::<T>)
    }
    pub fn window_observer<T: WindowObserver + Default>() -> Self {
        Self::new(Some(Self::key::<T>(T::identifier())), Assembled::window_observer::<T>)
    }
    /// One of many streams sharing window observer type `T`.
    pub fn window_observer_as<T: WindowObserver>(
        identifier: impl Into<String>, label: impl Into<String>, create: impl Fn() -> T + Send + Sync + 'static,
    ) -> Self {
        let (identifier, label) = (identifier.into(), label.into());
        Self::new(Some(Self::key::<T>(identifier.clone())), move |plugin| plugin.window_observer_as(identifier, label, create))
    }
    fn new(observer: Option<(String, TypeId)>, apply: impl FnOnce(Assembled) -> Assembled + Send + 'static) -> Self {
        Self { observer, apply: Box::new(apply) }
    }
    fn key<T: 'static>(identifier: String) -> (String, TypeId) {
        (identifier, TypeId::of::<T>())
    }
}

impl PluginResource {
    pub fn of<T: Resource>() -> Self {
        Self(Box::new(Assembled::resource::<T>))
    }
}

/* === Public Functions === */

/* === Private Functions === */

/// Qualify Every Plugin Record and Map Its Local Name to That Identity, the Same for a Host and a `Harness`.
fn bind_records(plugin: &str, records: &mut [RecordContract]) -> Arc<HashMap<String, String>> {
    let bind = |record: &mut RecordContract| {
        let metadata = record.metadata.as_mut().expect("Record Metadata");
        let identity = authoring::plugin_member(plugin, &metadata.identifier);
        (mem::replace(&mut metadata.identifier, identity.clone()), identity)
    };
    Arc::new(records.iter_mut().map(bind).collect())
}

fn lifecycle<H>(name: &'static str, handler: H) -> stream::Registration
where
    H: for<'a> AsyncFn(&'a operations::Context) -> Result<()> + Send + Sync + 'static,
{
    Box::new(move |plugin, executions, identifier| {
        let operation =
            operation::wire(format!("{identifier}.{name}"), Visibility::Protected, async move |transport: &native::Context, (): ()| {
                let _cleanup = (name == "finalize").then(|| Finalize(executions.clone()));
                let context = operations::Context::invocation(transport, &executions)?;
                if name == "initialize" {
                    executions.resources.activate();
                }
                let result = handler(&context).await;
                if name == "finalize" || result.is_err() && name == "initialize" {
                    executions.resources.close().await?;
                }
                result
            });
        plugin.register(|registrar| registrar.register(operation))
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{HostOperation, Lifecycle, Plugin, Visibility};
    use crate::operations::{Context, Operation};
    use crate::{Error, Lane, Result};
    use dokime_protocol::descriptor_pool;
    use harmos_protocol::{
        model::{Protobuf, lane_declaration},
        schema,
    };

    #[derive(crate::Row)]
    struct CollectionReading {
        value: f64,
    }

    #[derive(crate::Row)]
    struct CollectionLink {
        value: u64,
    }

    #[test]
    fn native_collections_register_grouped_members_without_product_producers() -> Result<()> {
        let first = ::harmos::plugin::Stream::<CollectionReading>::new("native.first");
        let second = ::harmos::plugin::Stream::<CollectionLink>::new("native.second");
        let collection = ::harmos::plugin::Collection::operation(async |_, _| Ok(()))
            .stream(first)
            .stream(second)
            .every(prost_types::Duration { seconds: 0, nanos: 25_000_000 });
        let declarations = Plugin {
            id: "native".into(),
            streams: vec![collection.into()],
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        assert_eq!(declarations.streams.len(), 2);
        let group = &declarations.streams[0].collection;
        assert!(!group.is_empty());
        assert!(declarations.streams.iter().all(|member| &member.collection == group));
        Ok(())
    }

    #[test]
    fn metadata_is_contributed_and_a_label_is_required() -> Result<()> {
        struct ObcPlugin;
        let bus = crate::Value {
            kind: Some(crate::value::Kind::Text("can".into())),
        };
        let declarations = Plugin {
            description: "Drives the on-board computer.".into(),
            tags: vec!["bench".into()],
            attributes: [("bus".into(), bus.clone())].into(),
            ..Plugin::of::<ObcPlugin>("1.0.0")
        }
        .declarations()?;
        let metadata = dokime_protocol::model::plugin_metadata(&declarations).expect("Plugin Metadata");
        assert_eq!((metadata.identifier.as_str(), metadata.label.as_str()), ("obc", "Obc"));
        assert_eq!(metadata.description, "Drives the on-board computer.");
        assert_eq!(metadata.tags, ["bench"]);
        assert_eq!(metadata.attributes["bus"], bus);

        let unlabelled = || Plugin {
            label: " ".into(),
            ..Plugin::of::<ObcPlugin>("1.0.0")
        };
        assert!(unlabelled().declarations().is_err());
        assert!(
            matches!(unlabelled().assemble().into_testing("case"), Err(Error::Invalid(message)) if message == "Declare Plugin obc: Give It a Label")
        );
        Ok(())
    }

    #[test]
    fn lanes_preserve_declarations_and_operation_assignments() -> Result<()> {
        let instrument = Lane::serial("instrument");
        let operation = Operation {
            lane: Some(instrument.clone()),
            ..Operation::new("example.measure", Visibility::Public, async |_: &Context, value: f64| Ok(value))
        };
        let declarations = Plugin {
            id: "example".into(),
            lanes: vec![instrument],
            operations: vec![operation],
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        assert_eq!(declarations.lanes.len(), 1);
        assert_eq!(declarations.lanes[0].name, "instrument");
        assert_eq!(declarations.lanes[0].capacity, Some(lane_declaration::Capacity::Serial(true)));
        let operation = declarations.operations.iter().find(|operation| operation.id == "example.measure").unwrap();
        assert_eq!(operation.lane, "instrument");

        let missing = Lane::serial("missing");
        let operation = Operation {
            lane: Some(missing),
            ..Operation::new("example.measure", Visibility::Public, async |_: &Context, value: f64| Ok(value))
        };
        let plugin = Plugin {
            id: "example".into(),
            operations: vec![operation],
            ..Plugin::of::<()>("1.0.0")
        };
        assert!(plugin.declarations().is_err());
        Ok(())
    }

    #[test]
    fn lifecycle_hooks_are_inert_protected_operations_with_final_identity() -> Result<()> {
        let declarations = Plugin {
            id: "author".into(),
            initialize: Some(Lifecycle::new(async |_| panic!("Inspecting Declarations Entered Initialize"))),
            finalize: Some(Lifecycle::new(async |_| panic!("Inspecting Declarations Entered Finalize"))),
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        for name in ["author.initialize", "author.finalize"] {
            let operation = declarations.operations.iter().find(|operation| operation.id == name).expect("Lifecycle Operation");
            assert_eq!(operation.visibility, Visibility::Protected as i32);
            assert_eq!(operation.request, "google.protobuf.Empty");
            assert_eq!(operation.response, "google.protobuf.Empty");
        }
        Ok(())
    }

    #[test]
    fn default_host_requirements_preserve_protocol_operation_kinds() -> Result<()> {
        // Compose the Complete Default Inventory Without Starting a Host.
        let declarations = Plugin {
            id: "requirements".into(),
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        assert_eq!(declarations.requires.len(), HostOperation::ALL.len());

        // Fingerprint Each Requirement From the Authoritative Protocol Kind.
        let pool = descriptor_pool();
        for requirement in declarations.requires {
            let (service, name) = requirement.id.split_once('/').expect("Host Operation Identity");
            let service = pool.get_service_by_name(service).expect("Host Service Descriptor");
            let method = service.methods().find(|method| method.name() == name).expect("Host Method Descriptor");
            let contract = Protobuf {
                descriptors: pool.encode_to_vec(),
                request: method.input().full_name().into(),
                response: method.output().full_name().into(),
                input: method.is_client_streaming().then(|| method.input().full_name().into()),
                output: method.is_server_streaming().then(|| method.output().full_name().into()),
            };
            let fingerprint = schema::host_fingerprint(&requirement.id, &contract).map_err(|error| Error::Invalid(error.to_string()))?;
            assert_eq!(requirement.fingerprint, fingerprint, "{}", requirement.id);
        }
        Ok(())
    }
}
