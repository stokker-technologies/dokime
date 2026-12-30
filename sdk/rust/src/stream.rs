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
use std::any::TypeId;
use std::future::Future;
use std::sync::Arc;
use std::{iter, time::Duration};

// Third Party Imports
use ::harmos::sdk::plugin::{self, CollectionOutput, Publisher};
use prost::Message;
use tokio::sync::{MappedMutexGuard, Mutex, MutexGuard};

// Local Imports
use crate::columns::Columns;
use crate::follow::{self, BinaryObserver, TextObserver};
use crate::operation::FutureResult;
use crate::operations;
use crate::rows::{Named, RecordType, Stream, StreamType};
use crate::{Context, Error, Result, context::Executions};

/* === Constants === */

/* === Macros === */

/// A Tuple of Rows: Each Position Names and Publishes Its Own Stream.
macro_rules! streams {
    ($($rows:ident $position:tt),+) => {
        impl<$($rows: Rows),+> Streams for ($($rows,)+) {
            type Names = ($(Named<$rows::Row>,)+);
            type Native = ($(plugin::Stream<$rows::Row>,)+);

            fn names() -> Self::Names {
                ($(<$rows::Row as Stream>::stream(),)+)
            }
            fn types(names: &Self::Names) -> Vec<StreamType> {
                vec![$(StreamType::from(&names.$position)),+]
            }
            fn native(names: &Self::Names, plugin: &str) -> Result<Self::Native> {
                Ok(($(names.$position.native(plugin)?,)+))
            }
            fn publish(self, streams: &Self::Native, output: &CollectionOutput) {
                $(for row in self.$position.rows() {
                    output.publish(&streams.$position, row);
                })+
            }
            fn answer(self, answer: &mut dyn FnMut(usize, Vec<u8>)) {
                $(for row in self.$position.rows() {
                    answer($position, row.encode_to_vec());
                })+
            }
            fn observe<Handler>(streams: Self::Native, sample: Handler) -> Sampling
            where
                Handler: for<'a> AsyncFn(&'a plugin::Context) -> Result<Self> + Send + Sync + 'static,
            {
                let declared = vec![$(streams.$position.clone().into()),+];
                Sampling::Collection(plugin::Collection {
                    streams: declared,
                    ..collect::<Self, Handler>(streams, sample)
                })
            }
        }
    };
}

/* === Type Aliases === */

pub(crate) type Registration = Box<dyn FnOnce(&mut plugin::Registrar<'_>, Executions, &str) -> Result<()> + Send>;

type Declare = Box<dyn FnOnce(&follow::Retired) -> Result<(Sampler, Registration)> + Send>;

type Register = Box<dyn FnOnce(&mut plugin::Registrar<'_>) -> Result<()>>;

/* === Structs === */

/// A stream fed by a handler that publishes its rows while someone listens, as in `Producer::new(Rail::stream(), publish)`.
pub struct Producer {
    pub(crate) stream: StreamType,
    pub(crate) register: Registration,
}

/// An observer a template or plugin lists, as in `observers: vec![ObserverType::of::<RailObserver>()]`.
///
/// Its streams and records come with it, and it is registered once however many templates list it.
pub struct ObserverType {
    pub(crate) kind: TypeId,
    pub(crate) streams: Vec<StreamType>,
    pub(crate) records: Vec<RecordType>,
    pub(crate) declare: Declare,
}

// The Same Observer Instance, Retained for In-Process Sampling Without a Host.
#[derive(Clone)]
pub(crate) struct Sampler {
    pub streams: Vec<StreamType>,
    pub interval: Duration,
    pub sample: Arc<dyn Sample>,
}

/// One Encoded Row an Observer Answered: Its Stream's Position and Its Sample's Offset in the Window.
pub(crate) struct Answer {
    pub stream: usize,
    pub offset: u64,
    pub row: Vec<u8>,
}

/// One Observer's Sampling State: Created on Its First Window, Closed When Sampling Stops.
struct Instance<T> {
    current: Mutex<Option<T>>,
    create: Box<dyn Fn() -> T + Send + Sync>,
}

struct Samples<T>(Arc<Instance<T>>);

struct Windows<T>(Arc<Instance<T>>);

/* === Enums === */

/// The Library's Side of an Observer: One Stream Sampled in Windows, or Several Streams Sampled Together.
#[doc(hidden)]
pub enum Sampling {
    Stream(Register, plugin::Observer),
    Collection(plugin::Collection),
}

/* === Traits === */

/// Answers One Granted Window With Its Encoded Rows, Until Sampling Stops.
pub(crate) trait Sample: Send + Sync {
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Answer>>;
    fn stop(&self) -> FutureResult<'_, ()>;
}

/// The rows of one stream that one sample answers: exactly one row, an `Option` of one, or a `Vec` of any number.
pub trait Rows: Send + 'static {
    type Row: Stream;
    /// Whether every sample answers exactly one row, so its stream can be read in windows.
    #[doc(hidden)]
    const ONE: bool = false;

    #[doc(hidden)]
    fn rows(self) -> impl Iterator<Item = Self::Row>;
}

/// What one sample answers: the rows of one stream, or a tuple with the rows of each stream it reads.
///
/// `type Streams = (Rail, Option<Trip>, Vec<Network>);` reads all three from one call to the instrument.
pub trait Streams: Sized + Send + 'static {
    /// Each stream under its identifier and label.
    type Names: Clone + Send + Sync + 'static;
    #[doc(hidden)]
    type Native: Clone + Send + Sync + 'static;

    /// Each stream as its struct declares it.
    fn names() -> Self::Names;
    #[doc(hidden)]
    fn types(names: &Self::Names) -> Vec<StreamType>;
    #[doc(hidden)]
    fn native(names: &Self::Names, plugin: &str) -> Result<Self::Native>;
    #[doc(hidden)]
    fn publish(self, streams: &Self::Native, output: &CollectionOutput);
    #[doc(hidden)]
    fn answer(self, answer: &mut dyn FnMut(usize, Vec<u8>));
    #[doc(hidden)]
    fn observe<H>(streams: Self::Native, sample: H) -> Sampling
    where
        H: for<'a> AsyncFn(&'a plugin::Context) -> Result<Self> + Send + Sync + 'static;
}

/// When an observer samples, what else it writes, and how it ends.
pub trait Schedule: Send + 'static {
    const INTERVAL: Duration = Duration::from_secs(1);
    /// A plugin duration setting that gives the interval instead.
    const INTERVAL_SETTING: &'static str = "";
    /// End the execution at the first failed sample; by default a failed sample stays a noted hole and sampling continues.
    const STRICT: bool = false;

    /// The records this observer writes with `ctx.record`, declared with it.
    fn records() -> Vec<RecordType> {
        Vec::new()
    }

    /// Release what this sampling period held; the next period starts a fresh instance.
    fn close(&mut self) -> impl Future<Output = Result<()>> {
        async { Ok(()) }
    }
}

/// Plugin sampling state, created anew for each sampling period; each call answers one sample.
pub trait Observer: Schedule {
    type Streams: Streams;

    /// The streams this observer feeds; override it to feed `Rail::named(...)` instead of `Rail::stream()`.
    fn streams() -> <Self::Streams as Streams>::Names {
        Self::Streams::names()
    }

    fn sample(&mut self, ctx: &operations::Context) -> impl Future<Output = Result<Self::Streams>>;
}

/// An observer answering a whole window per call, one row per sample.
///
/// Sample `i` of the window is due at `window.start + i * window.period`.
pub trait WindowObserver: Schedule {
    type Stream: Stream;
    /// A plugin duration setting that overrides the host's window length.
    const WINDOW_SETTING: &'static str = "";

    /// The stream this observer feeds; override it to feed `Rail::named(...)` instead of `Rail::stream()`.
    fn stream() -> Named<Self::Stream> {
        Self::Stream::stream()
    }

    fn sample(&mut self, ctx: &operations::Context, window: &plugin::Window) -> impl Future<Output = Result<Vec<Self::Stream>>>;
}

/* === Implementations === */

impl<T: Stream> Rows for T {
    type Row = T;
    const ONE: bool = true;

    fn rows(self) -> impl Iterator<Item = T> {
        iter::once(self)
    }
}

impl<T: Stream> Rows for Option<T> {
    type Row = T;

    fn rows(self) -> impl Iterator<Item = T> {
        self.into_iter()
    }
}

impl<T: Stream> Rows for Vec<T> {
    type Row = T;

    fn rows(self) -> impl Iterator<Item = T> {
        self.into_iter()
    }
}

impl<R: Rows> Streams for R {
    type Names = Named<R::Row>;
    type Native = plugin::Stream<R::Row>;

    fn names() -> Self::Names {
        R::Row::stream()
    }
    fn types(names: &Self::Names) -> Vec<StreamType> {
        vec![StreamType::from(names)]
    }
    fn native(names: &Self::Names, plugin: &str) -> Result<Self::Native> {
        names.native(plugin)
    }
    fn publish(self, stream: &Self::Native, output: &CollectionOutput) {
        for row in self.rows() {
            output.publish(stream, row);
        }
    }
    fn answer(self, answer: &mut dyn FnMut(usize, Vec<u8>)) {
        for row in self.rows() {
            answer(0, row.encode_to_vec());
        }
    }
    fn observe<H>(stream: Self::Native, sample: H) -> Sampling
    where
        H: for<'a> AsyncFn(&'a plugin::Context) -> Result<Self> + Send + Sync + 'static,
    {
        if !R::ONE {
            return Sampling::Collection(plugin::Collection {
                streams: vec![stream.clone().into()],
                ..collect::<Self, H>(stream, sample)
            });
        }
        let observer = plugin::Observer::new(&stream, async move |transport: &plugin::Context| {
            Ok(sample(transport).await?.rows().next().expect("One Row per Sample"))
        });
        Sampling::Stream(Box::new(move |registrar| registrar.register(stream)), observer)
    }
}

streams!(A 0, B 1);
streams!(A 0, B 1, C 2);
streams!(A 0, B 1, C 2, D 3);
streams!(A 0, B 1, C 2, D 3, E 4);
streams!(A 0, B 1, C 2, D 3, E 4, F 5);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11);
streams!(A 0, B 1, C 2, D 3, E 4, F 5, G 6, H 7, I 8, J 9, K 10, L 11, M 12);

impl Producer {
    pub fn new<T: Stream, H>(stream: Named<T>, handler: H) -> Self
    where
        H: for<'a> AsyncFn(&'a Context, Publisher<T>) -> Result<()> + Send + Sync + 'static,
    {
        Self {
            stream: StreamType::from(&stream),
            register: Box::new(move |registrar, executions, prefix| {
                let producer = plugin::Producer::new(async move |transport: &plugin::Context, publisher| {
                    let context = Context::publication(transport, &executions)?;
                    handler(&context, publisher).await
                });
                registrar.register(plugin::Stream {
                    producer: Some(producer),
                    ..stream.native(prefix)?
                })
            }),
        }
    }
}

impl ObserverType {
    /// An observer answering one sample per call.
    pub fn of<T: Observer + Default>() -> Self {
        Self::named(T::streams(), T::default)
    }

    /// An observer built by `create`, feeding the streams given here, as in
    /// `ObserverType::named(Rail::named("Channel 2", "channel_2"), || RailObserver { channel: 2 })`.
    pub fn named<T: Observer>(streams: <T::Streams as Streams>::Names, create: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self::new::<T>(T::Streams::types(&streams), T::records(), move |_| observer(streams, create))
    }

    /// An observer over the lines its files gain, with the record of its matches.
    pub fn text<T: TextObserver + Default>() -> Self {
        let mut records = T::records();
        records.push(T::matches().into());
        Self::new::<T>(vec![StreamType::from(&T::stream())], records, follow::text_observer::<T>)
    }

    /// An observer over the bytes its file gains.
    pub fn binary<T: BinaryObserver + Default>() -> Self {
        Self::new::<T>(T::Streams::types(&T::streams()), T::records(), follow::binary_observer::<T>)
    }

    /// An observer answering a whole window per call.
    pub fn window<T: WindowObserver + Default>() -> Self {
        Self::window_named(T::stream(), T::default)
    }

    /// A window observer built by `create`, feeding the stream given here.
    pub fn window_named<T: WindowObserver>(stream: Named<T::Stream>, create: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self::new::<T>(vec![StreamType::from(&stream)], T::records(), move |_| window_observer(stream, create))
    }

    fn new<T: 'static>(
        streams: Vec<StreamType>, records: Vec<RecordType>,
        declare: impl FnOnce(&follow::Retired) -> Result<(Sampler, Registration)> + Send + 'static,
    ) -> Self {
        Self {
            kind: TypeId::of::<T>(),
            streams,
            records,
            declare: Box::new(declare),
        }
    }
}

impl Sampling {
    /// Sample on `T`'s Schedule and Close Its Instance When Sampling Stops.
    fn register<T: Schedule>(
        self, registrar: &mut plugin::Registrar<'_>, interval: prost_types::Duration, instance: Arc<Instance<T>>,
    ) -> Result<()> {
        let on_stop = Some(plugin::Hook::new(async move |_: &plugin::Context| instance.stop().await));
        match self {
            Self::Stream(register, observer) => {
                register(registrar)?;
                registrar.register(plugin::Observer {
                    interval: Some(interval),
                    interval_setting: T::INTERVAL_SETTING.into(),
                    on_stop,
                    strict: T::STRICT,
                    ..observer
                })
            }
            Self::Collection(collection) => registrar.register(plugin::Collection {
                interval: Some(interval),
                interval_setting: T::INTERVAL_SETTING.into(),
                on_stop,
                strict: T::STRICT,
                ..collection
            }),
        }
    }
}

impl<T: Schedule> Instance<T> {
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
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Answer>> {
        Box::pin(async move {
            let context = operations::Context::from_inner(context.clone());
            let mut current = self.0.current().await;
            let mut rows = Vec::new();
            for offset in 0..window.count {
                current.sample(&context).await?.answer(&mut |stream, row| rows.push(Answer { stream, offset, row }));
            }
            Ok(rows)
        })
    }
    fn stop(&self) -> FutureResult<'_, ()> {
        Box::pin(self.0.stop())
    }
}

impl<T: WindowObserver> Sample for Windows<T> {
    fn rows<'a>(&'a self, context: &'a Context, window: &'a plugin::Window) -> FutureResult<'a, Vec<Answer>> {
        Box::pin(async move {
            let context = operations::Context::from_inner(context.clone());
            let rows = self.0.current().await.sample(&context, window).await?;
            // Encode as a Host Would, So a Test Refuses the Window a Host Refuses.
            Columns::of(&rows, window.count)?;
            let answer = |(offset, row): (u64, &T::Stream)| Answer {
                stream: 0,
                offset,
                row: row.encode_to_vec(),
            };
            Ok((0..).zip(&rows).map(answer).collect())
        })
    }
    fn stop(&self) -> FutureResult<'_, ()> {
        Box::pin(self.0.stop())
    }
}

/* === Public Functions === */

/// Declare an Observer Answering One Sample per Call.
pub(crate) fn observer<T: Observer>(
    names: <T::Streams as Streams>::Names, create: impl Fn() -> T + Send + Sync + 'static,
) -> Result<(Sampler, Registration)> {
    let instance = Instance::new(create);
    let streams = T::Streams::types(&names);
    let interval = interval::<T>(&streams)?;
    let sampler = Sampler {
        streams,
        interval: T::INTERVAL,
        sample: Arc::new(Samples(instance.clone())),
    };
    let registration: Registration = Box::new(move |registrar, executions, prefix| {
        let sampled = instance.clone();
        let sampling = T::Streams::observe(T::Streams::native(&names, prefix)?, async move |transport: &plugin::Context| {
            let context = operations::Context::invocation(transport, &executions)?;
            sampled.current().await.sample(&context).await
        });
        sampling.register(registrar, interval, instance)
    });
    Ok((sampler, registration))
}

/* === Private Functions === */

/// Declare an Observer Answering a Whole Window per Call.
fn window_observer<T: WindowObserver>(
    stream: Named<T::Stream>, create: impl Fn() -> T + Send + Sync + 'static,
) -> Result<(Sampler, Registration)> {
    let instance = Instance::new(create);
    let streams = vec![StreamType::from(&stream)];
    let interval = interval::<T>(&streams)?;
    let sampler = Sampler {
        streams,
        interval: T::INTERVAL,
        sample: Arc::new(Windows(instance.clone())),
    };
    let registration: Registration = Box::new(move |registrar, executions, prefix| {
        let stream = stream.native(prefix)?;
        let sampled = instance.clone();
        let observer = plugin::Observer {
            window_setting: T::WINDOW_SETTING.into(),
            ..plugin::Observer::window(&stream, async move |transport: &plugin::Context, window: &plugin::Window| {
                let context = operations::Context::invocation(transport, &executions)?;
                let rows = sampled.current().await.sample(&context, window).await?;
                Columns::of(&rows, window.count)
            })
        };
        let register: Register = Box::new(move |registrar| registrar.register(stream));
        Sampling::Stream(register, observer).register(registrar, interval, instance)
    });
    Ok((sampler, registration))
}

/// Publish Every Row of Each Sample to Its Stream.
fn collect<T: Streams, H>(streams: T::Native, sample: H) -> plugin::Collection
where
    H: for<'a> AsyncFn(&'a plugin::Context) -> Result<T> + Send + Sync + 'static,
{
    plugin::Collection::new(async move |transport: &plugin::Context, output: CollectionOutput| {
        sample(transport).await?.publish(&streams, &output);
        Ok(())
    })
}

fn interval<T: Schedule>(streams: &[StreamType]) -> Result<prost_types::Duration> {
    prost_types::Duration::try_from(T::INTERVAL).ok().filter(|_| !T::INTERVAL.is_zero()).ok_or_else(|| {
        let names = streams.iter().map(|stream| stream.identifier.as_str()).collect::<Vec<_>>().join(", ");
        Error::Invalid(format!("Declare Observer of {names}: Supply a Positive Interval"))
    })
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Observer, ObserverType, Schedule, WindowObserver};
    use crate::plugin::Window;
    use crate::rows::{Named, Row, Stream};
    use crate::templates::{Context, Step, Template};
    use crate::testing::Harness;
    use crate::{Plugin, Result, StreamContracts, Suite, card, data_expression, documents, operations};

    #[derive(dokime::Stream)]
    #[dokime(identifier = "shared.reading", label = "Shared Reading")]
    struct Reading {
        #[dokime(label = "Value")]
        value: u32,
    }

    #[derive(dokime::Stream)]
    struct Alarm {
        #[dokime(label = "Code")]
        code: u32,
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

    /// Reads Two Streams From One Call, the Second Only on Even Samples.
    #[derive(Default)]
    struct SupplyObserver {
        sampled: u32,
    }

    #[derive(Default)]
    struct HTTPProbeObserver;

    impl Schedule for SharedReading {
        const INTERVAL: Duration = Duration::from_millis(1);
    }

    impl Observer for SharedReading {
        type Streams = Reading;

        async fn sample(&mut self, ctx: &operations::Context) -> Result<Reading> {
            self.sampled += 1;
            Ok(Reading {
                value: ctx.plugin::<State>()?.value + self.sampled,
            })
        }
    }

    impl Schedule for SharedWindow {
        const INTERVAL: Duration = Duration::from_millis(1);
    }

    impl WindowObserver for SharedWindow {
        type Stream = Reading;

        async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<Vec<Reading>> {
            let base = ctx.plugin::<State>()?.value + self.sampled;
            self.sampled += window.count as u32;
            Ok((1..=window.count as u32).map(|offset| Reading { value: base + offset }).collect())
        }
    }

    impl Schedule for SupplyObserver {
        const INTERVAL: Duration = Duration::from_millis(1);
    }

    impl Observer for SupplyObserver {
        type Streams = (Reading, Option<Alarm>);

        async fn sample(&mut self, _: &operations::Context) -> Result<(Reading, Option<Alarm>)> {
            self.sampled += 1;
            let alarm = (self.sampled.is_multiple_of(2)).then_some(Alarm { code: self.sampled });
            Ok((Reading { value: self.sampled }, alarm))
        }
    }

    impl Schedule for HTTPProbeObserver {}

    impl Observer for HTTPProbeObserver {
        type Streams = Reading;

        fn streams() -> Named<Reading> {
            Reading::named("HTTP Probe", "http_probe")
        }

        async fn sample(&mut self, _: &operations::Context) -> Result<Reading> {
            Ok(Reading { value: 0 })
        }
    }

    /// A Plugin Whose One Template Waits Three Milliseconds While Its Observer Samples.
    fn waiting(observer: ObserverType) -> Plugin {
        let template = Template {
            identifier: "sample".into(),
            observers: vec![observer],
            steps: vec![Step {
                identifier: "sample".into(),
                ..Step::new("Sample", async |context: &Context| context.sleep(Duration::from_millis(3)).await)
            }],
            ..Template::of::<()>()
        };
        Plugin {
            identifier: "observer".into(),
            state: crate::plugin::State::new(State { value: 23 }),
            suites: vec![Suite {
                identifier: "observer.capture".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        }
    }

    #[tokio::test]
    async fn plugin_observers_keep_one_instance_per_sampling_period() -> Result<()> {
        for windowed in [false, true] {
            let observer = if windowed { ObserverType::window::<SharedWindow>() } else { ObserverType::of::<SharedReading>() };
            let report = Harness::new(waiting(observer), "observer.capture.sample").run().await?;
            assert!(report.failure().is_none(), "{report:?}");
            let samples = report.samples(Reading::stream())?;
            assert_eq!(samples.iter().map(|sample| sample.value.value).collect::<Vec<_>>(), [24, 25, 26]);
        }
        Ok(())
    }

    #[tokio::test]
    async fn one_sample_feeds_every_stream_its_observer_lists() -> Result<()> {
        let report = Harness::new(waiting(ObserverType::of::<SupplyObserver>()), "observer.capture.sample").run().await?;
        assert!(report.failure().is_none(), "{report:?}");
        let readings = report.samples(Reading::stream())?;
        assert_eq!(readings.iter().map(|sample| sample.value.value).collect::<Vec<_>>(), [1, 2, 3]);
        let alarms = report.samples(Alarm::stream())?;
        assert_eq!(alarms.iter().map(|sample| (sample.at, sample.value.code)).collect::<Vec<_>>(), [(readings[1].at, 2)]);

        // The Host Samples Both Streams Together and Reads Their Labels From One Declaration.
        let declarations = waiting(ObserverType::of::<SupplyObserver>()).declarations()?;
        assert_eq!(declarations.streams.len(), 2);
        assert!(!declarations.streams[0].collection.is_empty());
        assert_eq!(declarations.streams[0].collection, declarations.streams[1].collection);
        let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".StreamContracts")).expect("Stream Contracts");
        let contracts = <StreamContracts as prost::Message>::decode(section.payload.as_slice()).expect("Stream Contracts").streams;
        let labels = contracts.iter().map(|stream| (stream.identifier.as_str(), stream.fields[0].label.as_str())).collect::<Vec<_>>();
        assert_eq!(labels, [("observer.alarm", "Code"), ("observer.shared.reading", "Value")]);
        Ok(())
    }

    #[test]
    fn a_named_stream_is_registered_once_and_its_document_fields_are_qualified() -> Result<()> {
        let plot = documents::TimeSeries {
            y: vec![documents::Trace::from(HTTPProbeObserver::streams().field(Reading::value()))],
            ..Default::default()
        };
        let probe = documents::Section {
            identifier: "probe.section".into(),
            cards: vec![plot.into()],
            ..documents::Section::new("Probe")
        };
        let document = documents::Document {
            identifier: "probe.report".into(),
            sections: vec![probe],
            ..documents::Document::new("Probe")
        };
        let template = Template {
            identifier: "probe".into(),
            observers: vec![ObserverType::of::<HTTPProbeObserver>()],
            execution_document: Some(document.clone().into()),
            cycle_document: Some(document.into()),
            ..Template::of::<()>()
        };
        // The Template's Own Declaration Registers the Observer; the Plugin Need Not Repeat It.
        let declarations = Plugin {
            identifier: "probe".into(),
            suites: vec![Suite {
                identifier: "probe.probe".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        }
        .declarations()?;
        assert!(declarations.streams.iter().any(|stream| stream.id == "probe.http_probe"));
        let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".Suites")).expect("Declared Suites");
        let suites = <crate::Suites as prost::Message>::decode(section.payload.as_slice()).expect("Suites");
        let template = &suites.suites[0].templates[0];
        assert_eq!(template.execution_document, template.cycle_document);
        let document = template.execution_document.as_ref().unwrap();
        let Some(card::Body::Plot(plot)) = &document.sections[0].cards[0].body else { panic!("Plot Card") };
        let Some(data_expression::Kind::Stream(reference)) = &plot.traces[0].y.as_ref().unwrap().kind else { panic!("Stream Field") };
        assert_eq!(reference.identifier, "probe.http_probe");
        Ok(())
    }
}
