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
#[allow(clippy::too_many_arguments, reason = "Generated Calls Take Every Required Field of Their Request")]
mod host;
#[rustfmt::skip]
mod types;

/* === Re-Exports === */

pub use crate::follow::{BinaryObserver, Bytes, Line, LogHits, LogMatch, TextObserver};
pub use crate::operation::Handler;
pub use crate::rows::{Named, Record, RecordType, Row, Stream};
pub use crate::stream::{Observer, ObserverType, Producer, Rows, Schedule, Streams, WindowObserver};
pub use crate::suite::Suite;
pub use crate::template::{Case, Criterion, Materializer, Step, StepSelector, Template, TemplateParameters, TemplateStream};
pub use ::harmos::sdk::plugin::{Publisher, Window};
pub use types::*;
include!("host_exports.rs");

/* === Imports === */

// Standard Library Imports
use std::{
    any::{Any, TypeId},
    collections::{BTreeMap, HashMap, HashSet},
    env, error,
    marker::PhantomData,
    mem,
    sync::Arc,
};

// Third Party Imports
use ::harmos::sdk::{Visibility, plugin as native};
use tokio::{runtime::Builder, signal};

// Local Imports
use crate::SecretsDeclarations;
use crate::SettingsDeclarations;
use crate::context::{self, Executions};
use crate::message::Wire;
use crate::operation::{self, Operation};
use crate::operations::{self, Secret};
use crate::pages::Page;
use crate::requests::Request;
use crate::resource::{Resource, Resources};
use crate::rows::StreamType;
use crate::stream::{self, Sampler};
use crate::sync::SyncStore;
use crate::template::{Names, validate_names};
use crate::testing::Selected;
pub use crate::traceability::Traceability;
use crate::{Declarations, Error, Lane, Metadata, Result, Value};
use crate::{RecordContracts, StreamContracts, Suites};
use crate::{Setting, SettingDeclaration};
use crate::{authoring, client, configuration, follow};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/// Maps a Handler's Application Error to an Operation Error, or Leaves It to the Default Mapping.
pub type FailureMapper = Arc<dyn Fn(&(dyn error::Error + 'static)) -> Option<Error> + Send + Sync>;

type DependencyRegistration = Box<dyn FnOnce(&mut native::Registrar<'_>) -> ::harmos::sdk::Result<()> + Send>;

/* === Structs === */

struct Finalize(Executions);

/// A product plugin; compose it with `..Plugin::of::<T>(version)`. Composition is inert until declaration validation or serve.
pub struct Plugin {
    pub identifier: String,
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
    /// The observers it feeds streams from beside those its templates list.
    pub observers: Vec<ObserverType>,
    /// The streams it publishes itself.
    pub streams: Vec<Producer>,
    pub lanes: Vec<Lane>,
    pub resources: Vec<PluginResource>,
    pub settings: Vec<Setting>,
    pub secrets: Vec<Secret>,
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
    // Each Stream the Plugin Feeds, With the Observer Type Behind an Observed One.
    streams: Vec<StreamType>,
    observed: HashMap<String, TypeId>,
    samplers: Vec<Sampler>,
    follows: follow::Retired,
    dependencies: Vec<DependencyRegistration>,
    suites: Vec<crate::suite::Bound>,
    // Each Record Under Its Stored Name, by the Name Its Type States.
    records: Vec<RecordType>,
    names: Names,
    settings: Vec<SettingDeclaration>,
    resources: Resources,
    secrets: Vec<Secret>,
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
                suite.templates.iter().map(move |template| (template.marker, identifier.clone(), template.identifier().into()))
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
                streams: Vec::new(),
                observed: HashMap::new(),
                samplers: Vec::new(),
                follows: follow::Retired::default(),
                dependencies: Vec::new(),
                suites: Vec::new(),
                records: Vec::new(),
                names: Names::default(),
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

    /// Store a Record Once Under the Plugin's Name, However Many Templates and Observers List It.
    fn record(mut self, mut record: RecordType) -> Self {
        let assembly = &mut self.assembly;
        let name = record.name;
        let metadata = record.metadata_mut();
        if metadata.identifier.is_empty() {
            assembly.errors.push(format!("Declare Record \"{}\" ({}): Supply a Nonempty identifier", metadata.label, name));
            return self;
        }
        let stored = authoring::plugin_member(&assembly.identifier, &metadata.identifier);
        assembly.names.records.insert(mem::replace(&mut metadata.identifier, stored.clone()), stored);
        match assembly.records.iter().find(|known| known.metadata().identifier == record.metadata().identifier) {
            Some(known) if known.kind == record.kind && known.metadata() == record.metadata() => {}
            Some(known) => assembly.errors.push(format!(
                "Declare Record \"{}\" ({}): \"{}\" ({}) Already Uses {}; State Another identifier",
                record.metadata().label,
                name,
                known.metadata().label,
                known.name,
                known.metadata().identifier
            )),
            None => {
                assembly.dependencies.push(Box::new(record.register));
                assembly.records.push(record);
            }
        }
        self
    }
    // Remember the Name a Stream Is Stored Under, for the Documents That Read It.
    fn name_stream(&mut self, stream: &StreamType) {
        let stored = authoring::plugin_member(&self.assembly.identifier, &stream.identifier);
        self.assembly.names.streams.insert(stream.identifier.clone(), stored);
    }
    // Register the Observers and Records the Suite's Templates List, Once Each, Beside the Plugin's Own.
    fn suite(mut self, suite: Suite) -> Self {
        let mut bound = suite.bind(&self.assembly.identifier);
        for template in &mut bound.templates {
            self = mem::take(&mut template.observers).into_iter().fold(self, Assembled::observer);
            self = mem::take(&mut template.records).into_iter().fold(self, Assembled::record);
            for stream in template.producers.iter().map(|producer| &producer.stream).chain(&template.plugin_streams) {
                self.name_stream(stream);
            }
        }
        self.assembly.suites.push(bound);
        self
    }
    fn observer(mut self, observer: ObserverType) -> Self {
        for stream in &observer.streams {
            self.name_stream(stream);
        }
        let assembly = &mut self.assembly;
        if observer.streams.iter().all(|stream| assembly.observed.get(&stream.identifier) == Some(&observer.kind)) {
            return self;
        }
        for stream in &observer.streams {
            if assembly.observed.insert(stream.identifier.clone(), observer.kind).is_some() {
                assembly.errors.push(format!("Declare Observer of {}: Feed Each Stream From One Observer", stream.identifier));
                return self;
            }
        }
        match (observer.declare)(&assembly.follows) {
            Ok((sampler, registration)) => {
                assembly.streams.extend(observer.streams);
                assembly.samplers.push(sampler);
                assembly.registrations.push(registration);
            }
            Err(error) => assembly.errors.push(error.to_string()),
        }
        observer.records.into_iter().fold(self, Assembled::record)
    }
    fn producer(mut self, producer: Producer) -> Self {
        self.name_stream(&producer.stream);
        self.assembly.streams.push(producer.stream);
        self.assembly.registrations.push(producer.register);
        self
    }
    fn lane(mut self, lane: Lane) -> Self {
        self.assembly.lanes.push(lane);
        self
    }
    fn operation(mut self, operation: Operation) -> Self {
        match operation.registration(&self.assembly.identifier) {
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
    // Select One Template and What an In-Process Host Needs to Run It.
    pub(crate) fn into_testing(self, template: &str) -> Result<Selected> {
        let this = self.with_requirements();
        this.select_testing(template)
    }

    fn select_testing(self, template: &str) -> Result<Selected> {
        if !self.assembly.errors.is_empty() {
            return Err(Error::Invalid(self.assembly.errors.join("; ")));
        }
        let written = self.written_streams()?;
        let mut selected = Vec::new();
        for suite in self.assembly.suites {
            selected.extend(suite.templates.into_iter().filter(|candidate| candidate.identifier() == template));
        }
        if selected.len() != 1 {
            return Err(Error::Invalid(format!("Test Template: Declare Exactly One Template {template}")));
        }
        let template = selected.remove(0);
        let names = Arc::new(self.assembly.names);
        let template = template.parts(&self.assembly.identifier, &names)?;
        let mut samplers = self.assembly.samplers;
        for stream in samplers.iter_mut().flat_map(|sampler| &mut sampler.streams) {
            stream.identifier = authoring::plugin_member(&self.assembly.identifier, &stream.identifier);
        }
        Ok(Selected {
            names,
            plugin: self.assembly.identifier,
            template,
            requirements: self.assembly.requirements,
            state: self.assembly.state,
            samplers,
            written,
        })
    }

    // Finish Composition Without Opening a Socket or Running Author Callbacks.
    pub(crate) fn into_harmos(self) -> Result<native::Plugin> {
        self.with_requirements().assemble()
    }

    /// The Streams Templates List That Nothing in the Plugin Feeds, Which Their Steps Write, by Qualified Identifier.
    fn written_streams(&self) -> Result<BTreeMap<String, StreamType>> {
        let member = |stream: &StreamType| authoring::plugin_member(&self.assembly.identifier, &stream.identifier);
        let templates = self.assembly.suites.iter().flat_map(|suite| &suite.templates);
        let produced = templates.clone().flat_map(|template| &template.producers).map(|producer| &producer.stream);
        let fed = self.assembly.streams.iter().chain(produced).map(member).collect::<HashSet<_>>();
        let mut written = BTreeMap::<String, StreamType>::new();
        for stream in templates.flat_map(|template| &template.plugin_streams) {
            let identifier = member(stream);
            if written.get(&identifier).is_some_and(|shared| shared.message != stream.message) {
                return Err(Error::Invalid(format!("Declare Stream {identifier}: Share One Row Message Across Templates")));
            }
            if !fed.contains(&identifier) {
                written.insert(identifier, stream.clone());
            }
        }
        Ok(written)
    }

    fn assemble(self) -> Result<native::Plugin> {
        let written = self.written_streams()?;
        let Assembly {
            identifier,
            metadata,
            version,
            state,
            failure,
            requirements: _,
            streams: fed,
            observed: _,
            samplers: _,
            follows: _,
            dependencies,
            suites,
            records,
            names,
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
        validate_names(
            suites.iter().filter_map(|suite| suite.definition.metadata.as_ref().map(|metadata| metadata.identifier.as_str())),
            "Suite",
        )?;
        validate_names(suites.iter().flat_map(|suite| suite.templates.iter().map(|template| template.identifier())), "Template")?;
        validate_names(records.iter().map(|record| record.metadata().identifier.as_str()), "Record")?;
        validate_names(settings.iter().map(|setting| setting.name.as_str()), "Setting")?;
        validate_names(secrets.iter().map(|secret| secret.identifier), "Secret")?;
        let invalid = |secret: &&Secret| secret.default.is_some_and(|value| value.is_empty() || value.contains('\0'));
        if let Some(Secret { identifier, .. }) = secrets.iter().find(invalid) {
            return Err(Error::Invalid(format!("Declare Secret {identifier}: Supply a Nonempty Default Without NUL, or None")));
        }
        let secret_names = secrets.iter().map(|secret| secret.identifier.to_owned()).collect::<HashSet<_>>();
        let plugin = native::Plugin {
            lanes,
            failure_mapper: failure,
            ..native::Plugin::new(&identifier, version, |registrar| {
                for dependency in dependencies {
                    dependency(registrar)?;
                }
                registrar.register(native::Contribution(Wire(metadata)))?;
                if !secrets.is_empty() {
                    let secrets = secrets.into_iter().map(Into::into).collect();
                    registrar.register(native::Contribution(Wire(SecretsDeclarations { secrets })))?;
                }
                let mut executions = Executions::new(state, secret_names);
                executions.resources = Arc::new(resources);
                executions.names = Arc::new(names);
                let mut definitions = Vec::new();
                let mut streams = BTreeMap::new();
                for mut suite in suites {
                    for template in suite.templates {
                        suite.definition.templates.push(template.register(&identifier, registrar, executions.clone(), &mut streams)?);
                    }
                    definitions.push(suite.definition);
                }
                if !definitions.is_empty() {
                    crate::inputs::register(registrar, &identifier, &mut definitions)?;
                    registrar.register(native::Contribution(Wire(Suites { suites: definitions })))?;
                }
                for stream in fed {
                    let member = authoring::plugin_member(&identifier, &stream.identifier);
                    if streams.insert(member.clone(), stream).is_some() {
                        return Err(Error::Invalid(format!("Declare Stream {member}: Feed It From One Place")));
                    }
                }
                let mut contracts = streams.into_values().map(|stream| stream.contract(&identifier)).collect::<Vec<_>>();
                for stream in written.into_values() {
                    (stream.register)(registrar)?;
                    contracts.push(stream.written(&identifier)?);
                }
                if !contracts.is_empty() {
                    let streams = contracts;
                    registrar.register(native::Contribution(Wire(StreamContracts { streams })))?;
                }
                if !records.is_empty() {
                    let records = records.into_iter().map(|record| record.contract).collect();
                    registrar.register(native::Contribution(Wire(RecordContracts { records })))?;
                }
                if !settings.is_empty() {
                    registrar.register(SettingsDeclarations { values: settings })?;
                }
                for register in registrations {
                    register(registrar, executions.clone(), &identifier)?;
                }
                initialize(registrar, executions.clone(), &identifier)?;
                finalize(registrar, executions, &identifier)
            })?
        };
        plugin.declarations()?;
        Ok(plugin)
    }
}

impl Plugin {
    pub fn of<T>(version: impl Into<String>) -> Self {
        Self {
            identifier: authoring::code_name::<T>(true),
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
            observers: Vec::new(),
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
            identifier: self.identifier,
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
        for resource in self.resources {
            assembled = (resource.0)(assembled);
        }
        for setting in self.settings {
            assembled = assembled.setting(setting.into());
        }
        for secret in self.secrets {
            assembled.assembly.secrets.push(secret);
        }
        for producer in self.streams {
            assembled = assembled.producer(producer);
        }
        for observer in self.observers {
            assembled = assembled.observer(observer);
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
                let plugin = native::Plugin {
                    remote: true,
                    ..self.assemble().into_harmos()?
                };
                let mut listener = plugin.start(address).await?;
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

impl PluginResource {
    pub fn of<T: Resource>() -> Self {
        Self(Box::new(Assembled::resource::<T>))
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn lifecycle<H>(name: &'static str, handler: H) -> stream::Registration
where
    H: for<'a> AsyncFn(&'a operations::Context) -> Result<()> + Send + Sync + 'static,
{
    Box::new(move |registrar, executions, identifier| {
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
        registrar.register(operation)
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{HostOperation, Lifecycle, Plugin, Suite, Visibility};
    use crate::operations::{Context, Operation};
    use crate::templates::{Criterion, Step, Template};
    use crate::{Error, Lane, Result, Suites};
    use dokime_protocol::descriptor_pool;
    use harmos_protocol::{
        model::{Protobuf, lane_declaration},
        schema,
    };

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
            identifier: "example".into(),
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
            identifier: "example".into(),
            operations: vec![operation],
            ..Plugin::of::<()>("1.0.0")
        };
        assert!(plugin.declarations().is_err());
        Ok(())
    }

    #[test]
    fn identifiers_take_the_plugin_prefix_exactly_once() -> Result<()> {
        struct ClimateSuite;
        struct ThermalSoakTestTemplate;

        let template = |prefix: &str| Template {
            identifier: format!("{prefix}thermal_soak"),
            steps: vec![Step {
                identifier: format!("{prefix}heat"),
                ..Step::new("Heat", async |_: &crate::templates::Context| Ok(()))
            }],
            criteria: vec![Criterion {
                identifier: format!("{prefix}cool"),
                ..Criterion::new("Cool", async |_: &crate::templates::Context| Ok(true))
            }],
            ..Template::of::<ThermalSoakTestTemplate>()
        };
        let declared = |suite: Suite, operation: &str| -> Result<(Suites, Vec<String>)> {
            let declarations = Plugin {
                identifier: "bench".into(),
                suites: vec![suite],
                operations: vec![Operation::new(operation, Visibility::Public, async |_: &Context, value: f64| Ok(value))],
                ..Plugin::of::<()>("1.0.0")
            }
            .declarations()?;
            let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".Suites")).expect("Declared Suites");
            let suites = <Suites as prost::Message>::decode(section.payload.as_slice()).expect("Suites");
            Ok((suites, declarations.operations.into_iter().map(|operation| operation.id).collect()))
        };
        let identifier = |metadata: &Option<crate::Metadata>| metadata.as_ref().expect("Metadata").identifier.clone();

        // The Identifier a Type Gives and One Stated in Full Name the Same Suite.
        for stated in [None, Some("bench.climate")] {
            let mut suite = Suite {
                templates: vec![template("")],
                ..Suite::of::<ClimateSuite>()
            };
            if let Some(stated) = stated {
                suite.identifier = stated.into();
            }
            let (suites, operations) = declared(suite, "measure")?;
            assert_eq!(identifier(&suites.suites[0].metadata), "bench.climate");
            assert_eq!(identifier(&suites.suites[0].templates[0].metadata), "bench.climate.thermal_soak");
            assert_eq!(identifier(&suites.suites[0].templates[0].steps[0].metadata), "bench.climate.thermal_soak.heat");
            assert!(operations.contains(&"bench.climate.thermal_soak.cool".into()));
            assert!(operations.contains(&"bench.measure".into()));
        }

        // Templates, Members and Operations Stated in Full Stay as Written.
        let suite = Suite {
            templates: vec![template("bench.")],
            ..Suite::of::<ClimateSuite>()
        };
        let (suites, operations) = declared(suite, "bench.measure")?;
        assert_eq!(identifier(&suites.suites[0].templates[0].metadata), "bench.thermal_soak");
        for operation in ["bench.heat", "bench.cool", "bench.measure"] {
            assert!(operations.contains(&operation.into()), "{operation} in {operations:?}");
        }
        Ok(())
    }

    #[test]
    fn lifecycle_hooks_are_inert_protected_operations_with_final_identity() -> Result<()> {
        let declarations = Plugin {
            identifier: "author".into(),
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
            identifier: "requirements".into(),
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
