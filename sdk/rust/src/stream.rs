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
use std::time::Duration;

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

pub(crate) type Registration = Box<dyn FnOnce(plugin::Plugin, Executions, &str) -> Result<plugin::Plugin> + Send>;

/* === Structs === */

// An execution or plugin-wide stream with one protobuf message per sample.
/// A typed plugin stream; compose it with `..Stream::new(identifier, label)`.
pub struct Stream<T: Message> {
    pub identifier: String,
    pub description: String,
    pub producer: Option<Producer<T>>,
}

/// Publishes a stream's rows while it has a listener.
pub struct Producer<T: Message>(Box<dyn FnOnce(plugin::Stream<T>, Executions) -> plugin::Stream<T> + Send>);

// The Same Observer Instance, Retained for In-Process Sampling Without a Host.
#[derive(Clone)]
pub(crate) struct Sampler {
    pub stream: String,
    pub interval: Duration,
    pub types: FileDescriptorSet,
    pub name: String,
    pub sample: Arc<dyn Sample>,
}

/// Answers One Granted Window With One Encoded Row per Sample, Until Sampling Stops.
pub(crate) trait Sample: Send + Sync {
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Vec<u8>>>;
    fn stop(&self) -> FutureResult<'_, ()>;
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

/// An Observer's Stream: Its Row, Identity, Schedule and End of Sampling.
///
/// The identifier derives from the type name like a Python observer's; `IDENTIFIER` overrides it.
pub trait Sampling: Send + 'static {
    type Row: Payload;
    const IDENTIFIER: Option<&'static str> = None;
    const LABEL: Option<&'static str> = None;
    const INTERVAL: Duration = Duration::from_secs(1);
    /// A Plugin Duration Setting That Gives the Interval Instead.
    const INTERVAL_SETTING: &'static str = "";
    /// End the Execution at the First Failed Sample; by Default a Failed Sample Stays a Noted Hole and Sampling Continues.
    const STRICT: bool = false;

    /// Release What This Sampling Period Held; the Next Period Starts a Fresh Instance.
    fn close(&mut self) -> impl Future<Output = Result<()>> {
        async { Ok(()) }
    }

    /// The Plugin-Local Stream Identifier.
    fn identifier() -> String
    where
        Self: Sized,
    {
        Self::IDENTIFIER.map_or_else(|| authoring::code_name::<Self>(true), str::to_owned)
    }

    /// Reference One Row Field in Documents; Templates Qualify It Under the Plugin.
    fn field(name: impl Into<String>) -> DataExpression
    where
        Self: Sized,
    {
        FieldReference::new(Self::identifier()).field(name)
    }
}

/// Plugin Sampling State, Created Anew for Each Sampling Period; Each Call Answers One Sample.
pub trait Observer: Sampling {
    fn sample(&mut self, ctx: &operations::Context) -> impl Future<Output = Result<Self::Row>>;
}

/// An Observer Answering a Whole Window per Call; `Columns` Repeats Every Field of `Row` With Its Number and Type.
///
/// Sample `i` of the window is due at `window.start + i * window.period`.
pub trait WindowObserver: Sampling {
    type Columns: Message;
    /// A Plugin Duration Setting That Overrides the Host's Window Length.
    const WINDOW_SETTING: &'static str = "";

    fn sample(&mut self, ctx: &operations::Context, window: &plugin::Window) -> impl Future<Output = Result<Self::Columns>>;
}

/* === Implementations === */

impl<T: Message> Stream<T> {
    pub fn new(identifier: impl Into<String>, label: impl Into<String>) -> Self {
        let identifier = identifier.into();
        Self {
            description: label.into(),
            identifier,
            producer: None,
        }
    }
    pub fn identifier(&self) -> &str {
        &self.identifier
    }
    pub(crate) fn registration(self) -> Registration {
        Box::new(move |plugin, executions, prefix| {
            let identifier = authoring::plugin_member(prefix, &self.identifier);
            let stream = plugin::Stream::new(identifier).description(self.description);
            let stream = match self.producer {
                Some(producer) => (producer.0)(stream, executions),
                None => stream,
            };
            plugin.register(|registrar| registrar.register(stream))
        })
    }
}

impl<T: Message> Producer<T> {
    pub fn new<H>(handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context, Publisher<T>) -> Result<()> + Send + Sync + 'static,
    {
        Self(Box::new(move |stream, executions| {
            stream.publish_on(async move |transport: &plugin::Context, publisher| {
                let context = Context::publication(transport, &executions)?;
                handler(&context, publisher).await
            })
        }))
    }
}

impl<T: Message> AsRef<str> for Stream<T> {
    fn as_ref(&self) -> &str {
        &self.identifier
    }
}

impl<T: Sampling> Instance<T> {
    fn new(create: impl Fn() -> T + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self {
            current: Mutex::new(None),
            create: Box::new(create),
        })
    }

    /// The Current Instance, Created Anew When Sampling Starts.
    async fn current(&self) -> MappedMutexGuard<'_, T> {
        MutexGuard::map(self.current.lock().await, |current| current.get_or_insert_with(&self.create))
    }

    async fn stop(&self) -> Result<()> {
        let closing = self.current.lock().await.take();
        match closing {
            Some(mut closing) => closing.close().await,
            None => Ok(()),
        }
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
    fn stop(&self) -> FutureResult<'_, ()> {
        Box::pin(self.0.stop())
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
    fn stop(&self) -> FutureResult<'_, ()> {
        Box::pin(self.0.stop())
    }
}

/* === Public Functions === */

/// An Observer's Label, Derived From Its Type Name Like a Python Observer's Unless Declared.
pub(crate) fn label<T: Sampling>() -> String {
    T::LABEL.map_or_else(authoring::type_label::<T>, str::to_owned)
}

/// Declare an Observer Answering One Sample per Call.
pub(crate) fn observer<T: Observer>(
    identifier: String, label: String, create: impl Fn() -> T + Send + Sync + 'static,
) -> Result<(Sampler, Registration)> {
    let instance = Instance::new(create);
    declare(identifier, label, instance.clone(), Samples(instance), |stream, instance, executions| {
        plugin::Observer::new(stream, async move |transport: &plugin::Context| {
            let context = operations::Context::invocation(transport, &executions)?;
            let mut current = instance.current().await;
            Ok(current.sample(&context).await?.into_message())
        })
    })
}

/// Declare an Observer Answering a Whole Window per Call.
pub(crate) fn window_observer<T: WindowObserver>(
    identifier: String, label: String, create: impl Fn() -> T + Send + Sync + 'static,
) -> Result<(Sampler, Registration)> {
    let instance = Instance::new(create);
    declare(identifier, label, instance.clone(), Windows(instance), |stream, instance, executions| {
        plugin::Observer::window(stream, async move |transport: &plugin::Context, window: &plugin::Window| {
            let context = operations::Context::invocation(transport, &executions)?;
            let mut current = instance.current().await;
            current.sample(&context, window).await
        })
        .window_setting(T::WINDOW_SETTING)
    })
}

/* === Private Functions === */

/// Register an Observer's Stream; `observe` Builds the Library Observer Around the Shared Instance.
fn declare<T: Sampling>(
    identifier: String, label: String, instance: Arc<Instance<T>>, sample: impl Sample + 'static,
    observe: impl FnOnce(&plugin::Stream<<T::Row as Payload>::Message>, Arc<Instance<T>>, Executions) -> plugin::Observer + Send + 'static,
) -> Result<(Sampler, Registration)> {
    let interval = prost_types::Duration::try_from(T::INTERVAL)
        .ok()
        .filter(|_| !T::INTERVAL.is_zero())
        .ok_or_else(|| Error::Invalid(format!("Declare Observer {identifier}: Supply a Positive Interval")))?;
    let sampler = Sampler {
        stream: identifier.clone(),
        interval: T::INTERVAL,
        types: <<T::Row as Payload>::Message as ::harmos::Message>::types(),
        name: <<T::Row as Payload>::Message as ::harmos::Message>::name(),
        sample: Arc::new(sample),
    };
    let registration: Registration = Box::new(move |plugin, executions, prefix| {
        let stream = plugin::Stream::new(authoring::plugin_member(prefix, &identifier)).description(label);
        let stopping = instance.clone();
        let observer = observe(&stream, instance, executions);
        let observer = (if T::STRICT { observer.strict() } else { observer })
            .every(interval)
            .interval_setting(T::INTERVAL_SETTING)
            .on_stop(async move |_: &plugin::Context| stopping.stop().await);
        plugin.register(|registrar| {
            registrar.register(stream)?;
            registrar.register(observer)
        })
    });
    Ok((sampler, registration))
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

    use super::{Observer, Sampling, WindowObserver};
    use crate::operations;
    use crate::plugin::{PluginStream, Window};
    use crate::templates::{Context, Step, Template, TemplateStream};
    use crate::testing::Harness;
    use crate::{Plugin, Result, Suite, card, data_expression, documents};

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
    struct HTTPProbeObserver;

    impl Sampling for SharedReading {
        type Row = Reading;
        const IDENTIFIER: Option<&'static str> = Some("shared.reading");
        const INTERVAL: Duration = Duration::from_millis(1);
    }

    impl Observer for SharedReading {
        async fn sample(&mut self, ctx: &operations::Context) -> Result<Reading> {
            self.sampled += 1;
            Ok(Reading {
                value: ctx.plugin::<State>()?.value + self.sampled,
            })
        }
    }

    impl Sampling for SharedWindow {
        type Row = Reading;
        const IDENTIFIER: Option<&'static str> = Some("shared.reading");
        const INTERVAL: Duration = Duration::from_millis(1);
    }

    impl WindowObserver for SharedWindow {
        type Columns = Columns;

        async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<Columns> {
            let base = ctx.plugin::<State>()?.value + self.sampled;
            self.sampled += window.count as u32;
            Ok(Columns {
                value: (1..=window.count as u32).map(|offset| base + offset).collect(),
            })
        }
    }

    impl Sampling for HTTPProbeObserver {
        type Row = Reading;
    }

    impl Observer for HTTPProbeObserver {
        async fn sample(&mut self, _: &operations::Context) -> Result<Reading> {
            Ok(Reading { value: 0 })
        }
    }

    #[tokio::test]
    async fn plugin_observers_keep_one_instance_per_sampling_period_beside_an_idle_native_collection() -> Result<()> {
        for windowed in [false, true] {
            let unused = ::harmos::plugin::Collection::operation(async |_, _| panic!("An Unobserved Collection Must Stay Idle"))
                .stream(::harmos::plugin::Stream::<Reading>::new("observer.unused"))
                .every(prost_types::Duration { seconds: 0, nanos: 1_000_000 });
            let template = Template {
                id: "sample".into(),
                streams: vec![TemplateStream::observer::<SharedReading>()],
                steps: vec![Step {
                    id: "sample".into(),
                    ..Step::new("Sample", async |context: &Context| context.sleep(Duration::from_millis(3)).await)
                }],
                ..Template::of::<()>()
            };
            let observer =
                if windowed { PluginStream::window_observer::<SharedWindow>() } else { PluginStream::observer::<SharedReading>() };
            let plugin = Plugin {
                id: "observer".into(),
                state: crate::plugin::State::new(State { value: 23 }),
                streams: vec![unused.into(), observer],
                suites: vec![Suite {
                    id: "observer.capture".into(),
                    templates: vec![template],
                    ..Suite::of::<()>()
                }],
                ..Plugin::of::<()>("1.0.0")
            };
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
        let plot = documents::TimeSeries {
            traces: vec![documents::Trace::new(HTTPProbeObserver::field("value"))],
            ..Default::default()
        };
        let probe = documents::Section {
            id: "probe.section".into(),
            cards: vec![plot.into()],
            ..documents::Section::new("Probe")
        };
        let document = documents::Document {
            id: "probe.report".into(),
            sections: vec![probe],
            ..documents::Document::new("Probe")
        };
        let template = Template {
            id: "probe".into(),
            streams: vec![TemplateStream::observer::<HTTPProbeObserver>()],
            documents: vec![document.into()],
            ..Template::of::<()>()
        };
        let declarations = Plugin {
            id: "probe".into(),
            streams: vec![PluginStream::observer::<HTTPProbeObserver>()],
            suites: vec![Suite {
                id: "probe.probe".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        assert!(declarations.streams.iter().any(|stream| stream.id == "probe.http_probe_observer"));
        let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".Suites")).expect("Declared Suites");
        let suites = <crate::Suites as prost::Message>::decode(section.payload.as_slice()).expect("Suites");
        let Some(card::Body::Plot(plot)) = &suites.suites[0].templates[0].documents[0].sections[0].cards[0].body else {
            panic!("Plot Card")
        };
        let Some(data_expression::Kind::Stream(reference)) = &plot.traces[0].y.as_ref().unwrap().kind else { panic!("Stream Field") };
        assert_eq!(reference.identifier, "probe.http_probe_observer");
        // Python Refuses a Template Selecting an Observer Its Plugin Does Not Declare.
        let unregistered = Template {
            id: "probe".into(),
            streams: vec![TemplateStream::observer::<HTTPProbeObserver>()],
            ..Template::of::<()>()
        };
        let plugin = Plugin {
            id: "probe".into(),
            suites: vec![Suite {
                id: "probe.probe".into(),
                templates: vec![unregistered],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        };
        assert!(plugin.declarations().is_err());
        Ok(())
    }

    #[tokio::test]
    async fn the_harness_refuses_native_collection_sampling_without_a_product_host() {
        let collection = ::harmos::plugin::Collection::operation(async |_, _| Ok(()))
            .stream(::harmos::plugin::Stream::<Reading>::new("collector.native"))
            .every(prost_types::Duration { seconds: 0, nanos: 1_000_000 });
        let template = Template {
            id: "sample".into(),
            streams: vec![TemplateStream::external("collector.native")],
            steps: vec![Step {
                id: "sample".into(),
                ..Step::new("Sample", async |context: &Context| context.sleep(Duration::from_millis(1)).await)
            }],
            ..Template::of::<()>()
        };
        let plugin = Plugin {
            id: "collector".into(),
            streams: vec![collection.into()],
            suites: vec![Suite {
                id: "collector.capture".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        };
        assert!(Harness::new(plugin, "collector.capture.sample").run().await.is_err());
    }
}
