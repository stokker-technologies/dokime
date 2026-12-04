/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Stream

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::future::Future;
use std::sync::Arc;
use std::{marker::PhantomData, time::Duration};

// Third Party Imports
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use prost_types::FileDescriptorSet;
use tokio::sync::{MappedMutexGuard, Mutex, MutexGuard};

// Local Imports
use crate::authoring;
use crate::operation::FutureResult;
use crate::operations;
use crate::{Context, DataExpression, Error, FieldReference, Message, Payload, Result, context::Executions};
use ::harmos::plugin;

use ::harmos::plugin::Publisher;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

type Producer<T> = Box<dyn FnOnce(plugin::Stream<T>, Executions) -> plugin::Stream<T> + Send>;
pub(crate) type Registration = Box<dyn FnOnce(plugin::Plugin, Executions, &str) -> Result<plugin::Plugin> + Send>;

/* === Structs === */

// An execution or plugin-wide stream with one protobuf message per sample.
pub struct Stream<T: Message> {
    pub(crate) identifier: String,
    description: String,
    marker: PhantomData<fn() -> T>,
    producer: Option<Producer<T>>,
}

/// A Plugin Observer's In-Process Sampler and Its Host Registration.
pub(crate) struct Declared {
    pub sampler: Sampler,
    pub registration: Registration,
}

// The Same Observer Instance, Retained for In-Process Sampling Without a Host.
#[derive(Clone)]
pub(crate) struct Sampler {
    pub stream: String,
    pub interval: Option<Duration>,
    pub types: FileDescriptorSet,
    pub name: String,
    pub sample: Arc<dyn Sample>,
}

/// Answers One Granted Window With One Encoded Row per Sample.
pub(crate) trait Sample: Send + Sync {
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Vec<u8>>>;
}

/// One Observer's Sampling State: Created on Its First Window, Closed When Sampling Stops.
struct Instance<T> {
    current: Mutex<Option<T>>,
    create: Box<dyn Fn() -> T + Send + Sync>,
}

struct Samples<T>(Arc<Instance<T>>);

struct Windows<T>(Arc<Instance<T>>);

/* === Enums === */

/* === Traits === */

/// Plugin Sampling State, Created Anew for Each Sampling Period; Each Call Answers One Sample.
///
/// The identifier derives from the type name like a Python observer's; `IDENTIFIER` overrides it.
pub trait Observer: Send + 'static {
    type Row: Payload;
    const IDENTIFIER: Option<&'static str> = None;
    const LABEL: Option<&'static str> = None;
    const INTERVAL: Duration = Duration::from_secs(1);
    /// A Plugin Duration Setting That Gives the Interval Instead.
    const INTERVAL_SETTING: &'static str = "";

    fn sample(&mut self, ctx: &operations::Context) -> impl Future<Output = Result<Self::Row>>;

    fn close(&mut self) -> impl Future<Output = Result<()>> {
        async { Ok(()) }
    }

    /// The Plugin-Local Stream Identifier.
    fn identifier() -> String
    where
        Self: Sized,
    {
        identifier::<Self>(Self::IDENTIFIER)
    }

    /// Reference One Row Field in Documents; Templates Qualify It Under the Plugin.
    fn field(name: impl Into<String>) -> DataExpression
    where
        Self: Sized,
    {
        FieldReference::new(Self::identifier()).field(name)
    }
}

/// An Observer Answering a Whole Window per Call; `Columns` Repeats Every Field of `Row` With Its Number and Type.
///
/// Sample `i` of the window is due at `window.start + i * window.period`; the returned
/// columns hold one value per sample in every field.
pub trait WindowObserver: Send + 'static {
    type Row: Payload;
    type Columns: Message;
    const IDENTIFIER: Option<&'static str> = None;
    const LABEL: Option<&'static str> = None;
    const INTERVAL: Duration = Duration::from_secs(1);
    /// A Plugin Duration Setting That Gives the Interval Instead.
    const INTERVAL_SETTING: &'static str = "";
    /// A Plugin Duration Setting That Overrides the Host's Window Length.
    const WINDOW_SETTING: &'static str = "";

    fn sample(&mut self, ctx: &operations::Context, window: &plugin::Window) -> impl Future<Output = Result<Self::Columns>>;

    fn close(&mut self) -> impl Future<Output = Result<()>> {
        async { Ok(()) }
    }

    /// The Plugin-Local Stream Identifier.
    fn identifier() -> String
    where
        Self: Sized,
    {
        identifier::<Self>(Self::IDENTIFIER)
    }

    /// Reference One Row Field in Documents; Templates Qualify It Under the Plugin.
    fn field(name: impl Into<String>) -> DataExpression
    where
        Self: Sized,
    {
        FieldReference::new(Self::identifier()).field(name)
    }
}

/* === Implementations === */

impl<T: Message> Stream<T> {
    pub fn of<H: Fn() -> Self>(_: H, label: impl Into<String>) -> Self {
        Self::new(authoring::code_name::<H>(false), label)
    }

    pub fn new(identifier: impl Into<String>, label: impl Into<String>) -> Self {
        let identifier = identifier.into();
        Self {
            description: label.into(),
            marker: PhantomData,
            identifier,
            producer: None,
        }
    }
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }
    pub fn publish_on<H>(mut self, handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context, Publisher<T>) -> Result<()> + Send + Sync + 'static,
    {
        self.producer = Some(Box::new(move |stream, executions| {
            stream.publish_on(async move |transport: &plugin::Context, publisher| {
                let context = Context::publication(transport, &executions)?;
                handler(&context, publisher).await
            })
        }));
        self
    }
    pub(crate) fn registration(self) -> Registration {
        Box::new(move |plugin, executions, prefix| {
            let identifier = authoring::plugin_member(prefix, &self.identifier);
            let stream = plugin::Stream::new(identifier).description(self.description);
            let stream = match self.producer {
                Some(producer) => producer(stream, executions),
                None => stream,
            };
            plugin.register(|registrar| registrar.register(stream))
        })
    }
}

impl<T: Message> AsRef<str> for Stream<T> {
    fn as_ref(&self) -> &str {
        &self.identifier
    }
}

impl Declared {
    /// Register an Observer Whose Instances Answer One Sample per Call.
    pub(crate) fn observer<T: Observer>(identifier: String, label: String, create: impl Fn() -> T + Send + Sync + 'static) -> Result<Self> {
        let interval = interval(&identifier, T::INTERVAL)?;
        let instance = Arc::new(Instance::new(create));
        let sampler = Sampler::new::<<T::Row as Payload>::Message>(&identifier, T::INTERVAL, Arc::new(Samples(instance.clone())));
        let registration: Registration = Box::new(move |plugin, executions, prefix| {
            let stream =
                plugin::Stream::<<T::Row as Payload>::Message>::new(authoring::plugin_member(prefix, &identifier)).description(label);
            let sampled = instance.clone();
            let observer = plugin::Observer::new(&stream, async move |transport: &plugin::Context| {
                let context = operations::Context::invocation(transport, &executions)?;
                let mut current = sampled.current().await;
                Ok(current.sample(&context).await?.into_message())
            })
            .every(interval)
            .interval_setting(T::INTERVAL_SETTING)
            .on_stop(async move |_: &plugin::Context| {
                let closing = instance.current.lock().await.take();
                match closing {
                    Some(mut closing) => closing.close().await,
                    None => Ok(()),
                }
            });
            plugin.register(|registrar| {
                registrar.register(stream)?;
                registrar.register(observer)
            })
        });
        Ok(Self { sampler, registration })
    }

    /// Register an Observer Whose Instances Answer a Whole Window per Call.
    pub(crate) fn window_observer<T: WindowObserver>(
        identifier: String, label: String, create: impl Fn() -> T + Send + Sync + 'static,
    ) -> Result<Self> {
        let interval = interval(&identifier, T::INTERVAL)?;
        let instance = Arc::new(Instance::new(create));
        let sampler = Sampler::new::<<T::Row as Payload>::Message>(&identifier, T::INTERVAL, Arc::new(Windows(instance.clone())));
        let registration: Registration = Box::new(move |plugin, executions, prefix| {
            let stream =
                plugin::Stream::<<T::Row as Payload>::Message>::new(authoring::plugin_member(prefix, &identifier)).description(label);
            let sampled = instance.clone();
            let observer = plugin::Observer::window(&stream, async move |transport: &plugin::Context, window: &plugin::Window| {
                let context = operations::Context::invocation(transport, &executions)?;
                let mut current = sampled.current().await;
                current.sample(&context, window).await
            })
            .every(interval)
            .interval_setting(T::INTERVAL_SETTING)
            .window_setting(T::WINDOW_SETTING)
            .on_stop(async move |_: &plugin::Context| {
                let closing = instance.current.lock().await.take();
                match closing {
                    Some(mut closing) => closing.close().await,
                    None => Ok(()),
                }
            });
            plugin.register(|registrar| {
                registrar.register(stream)?;
                registrar.register(observer)
            })
        });
        Ok(Self { sampler, registration })
    }
}

impl Sampler {
    fn new<T: Message>(stream: &str, interval: Duration, sample: Arc<dyn Sample>) -> Self {
        Self {
            stream: stream.to_owned(),
            interval: Some(interval),
            types: T::types(),
            name: T::name(),
            sample,
        }
    }
}

impl<T: Send> Instance<T> {
    fn new(create: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self {
            current: Mutex::new(None),
            create: Box::new(create),
        }
    }

    /// The Current Instance, Created Anew When Sampling Starts.
    async fn current(&self) -> MappedMutexGuard<'_, T> {
        MutexGuard::map(self.current.lock().await, |current| current.get_or_insert_with(&self.create))
    }
}

impl<T: Observer> Sample for Samples<T> {
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Vec<u8>>> {
        Box::pin(async move {
            let context = operations::Context::from_inner(context.clone());
            let mut current = self.0.current().await;
            let mut rows = Vec::with_capacity(usize::try_from(window.count).unwrap_or_default());
            for _ in 0..window.count {
                rows.push(prost::Message::encode_to_vec(&current.sample(&context).await?.into_message()));
            }
            Ok(rows)
        })
    }
}

impl<T: WindowObserver> Sample for Windows<T> {
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Vec<u8>>> {
        Box::pin(async move {
            let context = operations::Context::from_inner(context.clone());
            let columns = self.0.current().await.sample(&context, window).await?;
            columns_rows::<<T::Row as Payload>::Message, T::Columns>(&prost::Message::encode_to_vec(&columns), window.count)
        })
    }
}

/* === Public Functions === */

/// An Observer's Label, Derived From Its Type Name Like a Python Observer's Unless Declared.
pub(crate) fn label<T>(declared: Option<&str>) -> String {
    declared.map_or_else(authoring::type_label::<T>, str::to_owned)
}

/* === Private Functions === */

/// The Python Rule: the Type Name in Snake Case Unless Declared.
fn identifier<T>(declared: Option<&str>) -> String {
    declared.map_or_else(|| authoring::code_name::<T>(true), str::to_owned)
}

fn interval(identifier: &str, interval: Duration) -> Result<prost_types::Duration> {
    if interval.is_zero() {
        return Err(Error::Invalid(format!("Declare Observer {identifier}: Supply a Positive Interval")));
    }
    prost_types::Duration::try_from(interval).map_err(|error| Error::Invalid(format!("Declare Observer {identifier}: {error}")))
}

/// Split Encoded Columns Into One Encoded Row per Sample, Refusing a Column of Another Length.
fn columns_rows<T: Message, C: Message>(columns: &[u8], count: u64) -> Result<Vec<Vec<u8>>> {
    let invalid = |error: String| Error::Invalid(format!("Answer Sample Window: {error}"));
    let descriptor = |types, name: String| -> Result<MessageDescriptor> {
        let pool = DescriptorPool::from_file_descriptor_set(types).map_err(|error| invalid(error.to_string()))?;
        pool.get_message_by_name(&name).ok_or_else(|| invalid(format!("declare the message {name}")))
    };
    let (row, layout) = (descriptor(T::types(), T::name())?, descriptor(C::types(), C::name())?);
    let columns = DynamicMessage::decode(layout.clone(), columns).map_err(|error| invalid(error.to_string()))?;
    let count = usize::try_from(count).map_err(|error| invalid(error.to_string()))?;
    let mut rows = vec![DynamicMessage::new(row); count];
    for field in layout.fields() {
        let value = columns.get_field(&field);
        let Some(values) = value.as_list().filter(|values| values.len() == count) else {
            return Err(invalid(format!("send {count} values in column `{}`", field.name())));
        };
        for (row, value) in rows.iter_mut().zip(values) {
            row.try_set_field_by_number(field.number(), value.clone()).map_err(|error| invalid(error.to_string()))?;
        }
    }
    let rows = rows.iter().map(prost::Message::encode_to_vec).collect();
    Ok(rows)
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Observer, WindowObserver};
    use crate::operations;
    use crate::plugin::Window;
    use crate::templates::{Context, Step, Template};
    use crate::testing::Harness;
    use crate::{Document, Plugin, Result, Suite, card, data_expression, model};

    #[derive(crate::Row)]
    struct Reading {
        value: u32,
    }

    #[derive(crate::Message)]
    struct Columns {
        value: Vec<u32>,
    }

    struct State {
        value: u32,
    }

    /// Adds Its Sample Count to the Plugin State, So Rows Show One Instance Across Windows.
    #[derive(Default)]
    struct SharedReading {
        sampled: u32,
    }

    #[derive(Default)]
    struct SharedWindow {
        sampled: u32,
    }

    #[derive(Default)]
    struct ObservedReading;

    #[derive(Default)]
    struct HTTPProbeObserver;

    impl Observer for SharedReading {
        type Row = Reading;
        const IDENTIFIER: Option<&'static str> = Some("shared.reading");
        const INTERVAL: Duration = Duration::from_millis(1);

        async fn sample(&mut self, ctx: &operations::Context) -> Result<Reading> {
            self.sampled += 1;
            Ok(Reading {
                value: ctx.plugin::<State>()?.value + self.sampled,
            })
        }
    }

    impl WindowObserver for SharedWindow {
        type Row = Reading;
        type Columns = Columns;
        const IDENTIFIER: Option<&'static str> = Some("shared.reading");
        const INTERVAL: Duration = Duration::from_millis(1);

        async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<Columns> {
            let base = ctx.plugin::<State>()?.value + self.sampled;
            self.sampled += window.count as u32;
            Ok(Columns {
                value: (1..=window.count as u32).map(|offset| base + offset).collect(),
            })
        }
    }

    impl Observer for ObservedReading {
        type Row = Reading;
        const IDENTIFIER: Option<&'static str> = Some("observed");
        const INTERVAL: Duration = Duration::from_millis(1);

        async fn sample(&mut self, _: &operations::Context) -> Result<Reading> {
            Ok(Reading { value: 7 })
        }
    }

    impl Observer for HTTPProbeObserver {
        type Row = Reading;

        async fn sample(&mut self, _: &operations::Context) -> Result<Reading> {
            Ok(Reading { value: 0 })
        }
    }

    #[tokio::test]
    async fn plugin_observers_use_operation_context_and_keep_one_instance_per_sampling_period() -> Result<()> {
        for windowed in [false, true] {
            let template = Template::of::<()>()
                .identifier("sample")
                .uses_observer(SharedReading::identifier())
                .step(Step::new("Sample", async |context: &Context| context.sleep(Duration::from_millis(3)).await).identifier("sample"));
            let plugin = Plugin::of::<()>("1.0.0").identifier("observer").state(State { value: 23 });
            let plugin = if windowed { plugin.window_observer::<SharedWindow>() } else { plugin.observer::<SharedReading>() }
                .suite(Suite::of::<()>().identifier("observer.capture").template(template));
            let report = Harness::new(plugin, "observer.capture.sample").run().await?;
            assert!(report.failure().is_none(), "{report:?}");
            let samples = report.samples::<Reading>("observer.shared.reading")?;
            assert_eq!(samples.iter().map(|sample| sample.value.value).collect::<Vec<_>>(), [24, 25, 26]);
        }
        Ok(())
    }

    #[test]
    fn observer_types_take_python_identifiers_and_qualify_their_document_fields() -> Result<()> {
        // Python's build_identifier("HTTPProbeObserver", class_name=True) Splits the Acronym Before the Next Word.
        assert_eq!(HTTPProbeObserver::identifier(), "http_probe_observer");
        let document =
            Document::new("Probe").id("probe.report").section(model::Section::new("Probe").id("probe.section").plot(crate::Plot {
                y: vec![HTTPProbeObserver::field("value")],
                ..Default::default()
            }));
        let template = Template::of::<()>().identifier("probe").uses_observer(HTTPProbeObserver::identifier()).document(document);
        let declarations = Plugin::of::<()>("1.0.0")
            .identifier("probe")
            .observer::<HTTPProbeObserver>()
            .suite(Suite::of::<()>().identifier("probe.probe").template(template))
            .declarations()?;
        assert!(declarations.streams.iter().any(|stream| stream.id == "probe.http_probe_observer"));
        let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".Suites")).expect("Declared Suites");
        let suites = <crate::Suites as prost::Message>::decode(section.payload.as_slice()).expect("Suites");
        let Some(card::Body::Plot(plot)) = &suites.suites[0].templates[0].documents[0].sections[0].cards[0].body else {
            panic!("Plot Card")
        };
        let Some(data_expression::Kind::Stream(reference)) = &plot.y[0].kind else { panic!("Stream Field") };
        assert_eq!(reference.identifier, "probe.http_probe_observer");
        // Python Refuses a Template Selecting an Observer Its Plugin Does Not Declare.
        let unregistered = Template::of::<()>().identifier("probe").uses_observer("missing");
        let plugin =
            Plugin::of::<()>("1.0.0").identifier("probe").suite(Suite::of::<()>().identifier("probe.probe").template(unregistered));
        assert!(plugin.declarations().is_err());
        Ok(())
    }

    #[tokio::test]
    async fn an_unused_native_collection_does_not_block_ordinary_harness_observers() -> Result<()> {
        let unused = ::harmos::plugin::Collection::operation(async |_, _| panic!("An Unobserved Collection Must Stay Idle"))
            .stream(::harmos::plugin::Stream::<Reading>::new("observer.unused"))
            .every(prost_types::Duration { seconds: 0, nanos: 1_000_000 });
        let template = Template::of::<()>()
            .identifier("sample")
            .uses_observer(ObservedReading::identifier())
            .step(Step::new("Sample", async |context: &Context| context.sleep(Duration::from_millis(1)).await).identifier("sample"));
        let plugin = Plugin::of::<()>("1.0.0")
            .identifier("observer")
            .observer::<ObservedReading>()
            .collection(unused)
            .suite(Suite::of::<()>().identifier("observer.capture").template(template));
        let report = Harness::new(plugin, "observer.capture.sample").run().await?;
        assert!(report.failure().is_none(), "{report:?}");
        assert_eq!(report.samples::<Reading>("observer.observed")?.iter().map(|row| row.value.value).collect::<Vec<_>>(), [7]);
        Ok(())
    }

    #[tokio::test]
    async fn the_harness_refuses_native_collection_sampling_without_a_product_host() {
        let collection = ::harmos::plugin::Collection::operation(async |_, _| Ok(()))
            .stream(::harmos::plugin::Stream::<Reading>::new("collector.native"))
            .every(prost_types::Duration { seconds: 0, nanos: 1_000_000 });
        let template = Template::of::<()>()
            .identifier("sample")
            .uses_stream("collector.native")
            .step(Step::new("Sample", async |context: &Context| context.sleep(Duration::from_millis(1)).await).identifier("sample"));
        let plugin = Plugin::of::<()>("1.0.0")
            .identifier("collector")
            .collection(collection)
            .suite(Suite::of::<()>().identifier("collector.capture").template(template));
        assert!(Harness::new(plugin, "collector.capture.sample").run().await.is_err());
    }
}
