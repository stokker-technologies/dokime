/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Thermal Suite Shared by Every SDK System Story

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime::RetryPolicy;
use dokime::Severity;
use dokime::documents::{Document, Records, Section, TimeSeries, Trace};
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::{Case, Check, Context, Materializer, SampleTimes};
use dokime::{Setting, SettingKind};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

struct ThermalPlugin;
struct ThermalSuite;
struct CycleTestTemplate;
struct LoadTestTemplate;

#[derive(dokime::Message)]
#[dokime(package = "thermal")]
struct Echo {
    value: Vec<u8>,
}

#[derive(dokime::Parameters)]
struct LoadParameters {
    #[dokime(label = "Single Stream", default = false)]
    burst: bool,
}

#[derive(dokime::Stream)]
#[dokime(package = "thermal", label = "Temperature")]
struct Temperature {
    #[dokime(label = "Temperature", unit = "°C")]
    celsius: f64,
}

/// What the Chamber Controller Logged While It Ramped, Read Back at Once.
#[derive(dokime::Stream)]
#[dokime(package = "thermal", label = "Ramp Profile")]
struct RampProfile {
    #[dokime(label = "Setpoint", unit = "°C")]
    setpoint: f64,
    #[dokime(label = "Heater On")]
    heater: Option<bool>,
}

#[derive(dokime::Parameters)]
struct Parameters {
    #[dokime(label = "Temperature Limit", unit = "°C", default = 85.0)]
    limit: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "thermal", label = "Door Check")]
struct Door {
    #[dokime(label = "Closed")]
    closed: bool,
}

#[derive(Clone, dokime::Stream)]
#[dokime(package = "thermal", label = "Exact Counter")]
struct Counter {
    #[dokime(label = "Count")]
    value: u64,
}

struct Bench {
    limit: f64,
}

/// Approaches the Chamber Target on Each Granted Sample.
struct TemperatureObserver {
    celsius: f64,
}

/// A 1 kHz Stream Answers Each Host Window at Once.
#[derive(Default)]
struct CounterObserver;

#[derive(Default)]
struct Burst;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Default for TemperatureObserver {
    fn default() -> Self {
        Self { celsius: 23.0 }
    }
}

impl Schedule for TemperatureObserver {}

impl Observer for TemperatureObserver {
    type Streams = Temperature;

    async fn sample(&mut self, _: &operations::Context) -> Result<Temperature> {
        self.celsius += (84.0 - self.celsius) * 0.25;
        Ok(Temperature { celsius: self.celsius })
    }
}

impl Schedule for CounterObserver {
    const INTERVAL: Duration = Duration::from_millis(1);
}

impl WindowObserver for CounterObserver {
    type Stream = Counter;

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<Vec<Counter>> {
        counter(window)
    }
}

impl Schedule for Burst {
    const INTERVAL: Duration = Duration::from_millis(1);
    const INTERVAL_SETTING: &'static str = "load_interval";
}

impl WindowObserver for Burst {
    type Stream = Counter;

    fn stream() -> Named<Counter> {
        Counter::named("Single-Stream Ceiling", "burst")
    }

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<Vec<Counter>> {
        counter(window)
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn channel(index: u32) -> Named<Counter> {
    Counter::named(format!("Channel {index:03}"), format!("channel_{index:03}"))
}

fn main() -> Result<()> {
    let temperature = TimeSeries {
        label: "Temperature".into(),
        identifier: "thermal.temperature.plot".into(),
        y: vec![Trace::from(Temperature::celsius())],
        ..Default::default()
    };
    let records = Records {
        identifier: "thermal.records".into(),
        ..Default::default()
    };
    let evidence = Section {
        identifier: "thermal.evidence".into(),
        cards: vec![temperature.into(), records.into()],
        ..Section::new("Evidence")
    };
    let report = Document {
        identifier: "thermal.report".into(),
        sections: vec![evidence],
        ..Document::new("Thermal Report")
    };
    let ramp = Step {
        identifier: "ramp".into(),
        policy: Some(OperationPolicy {
            retries: Some(RetryPolicy {
                total_attempts: 3,
                initial: Duration::from_millis(100),
                ..Default::default()
            }),
            ..Default::default()
        }),
        replay_safe: true,
        ..Step::new("Ramp to Target", ramp)
    };
    let template = Template {
        label: "Thermal Cycle".into(),
        parameters: TemplateParameters::of::<Parameters>(),
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            ramp,
            Step {
                identifier: "hold".into(),
                repeatable: true,
                ..Step::new("Hold", hold)
            },
        ],
        criteria: vec![Criterion {
            identifier: "within_limit".into(),
            ..Criterion::new("Temperature Within Limit", within_limit)
        }],
        cleanup: Some(Handler::new(cleanup)),
        observers: vec![ObserverType::of::<TemperatureObserver>(), ObserverType::window::<CounterObserver>()],
        streams: vec![RampProfile::stream().into()],
        records: vec![Door::record().into()],
        execution_document: Some(report.into()),
        ..Template::of::<CycleTestTemplate>()
    };
    let channels = (0..128).map(|index| ObserverType::window_named(channel(index), CounterObserver::default));
    let load = Template {
        label: "Thermal Load".into(),
        parameters: TemplateParameters::of::<LoadParameters>(),
        initialize: Some(Handler::new(async |ctx: &Context| ctx.progress(0, 1, "Hold").await)),
        steps: vec![Step {
            identifier: "hold".into(),
            ..Step::new("Hold", load_hold)
        }],
        materialize: Some(Materializer::new(|parameters: LoadParameters| {
            let streams =
                if parameters.burst { vec![Burst::stream().into()] } else { (0..128).map(|index| channel(index).into()).collect() };
            Ok(Case {
                streams: Some(streams),
                ..Case::default()
            })
        })),
        observers: channels.chain([ObserverType::window::<Burst>()]).collect(),
        ..Template::of::<LoadTestTemplate>()
    };
    let load_interval = Setting {
        identifier: "load_interval".into(),
        label: "Load Interval".into(),
        description: String::new(),
        kind: SettingKind::Duration {
            default: Duration::from_millis(1),
            minimum: None,
            maximum: None,
            choices: Vec::new(),
        },
        required: false,
    };
    let suite = Suite {
        identifier: "thermal.thermal".into(),
        templates: vec![template, load],
        ..Suite::of::<ThermalSuite>()
    };
    let plugin = Plugin {
        operations: vec![Operation::new("thermal.echo", Visibility::Public, echo)],
        settings: vec![load_interval],
        suites: vec![suite],
        ..Plugin::of::<ThermalPlugin>("1.0.0")
    };
    plugin.run()
}

async fn echo(_: &operations::Context, request: Echo) -> Result<Echo> {
    Ok(request)
}

async fn load_hold(ctx: &Context) -> Result<()> {
    ctx.cancelled().await;
    Ok(())
}

async fn initialize(ctx: &Context) -> Result<()> {
    let parameters = ctx.parameters::<Parameters>()?;
    ctx.set(Bench { limit: parameters.limit });
    ctx.log(Severity::Info, "Initialized").await
}

async fn ramp(ctx: &Context) -> Result<()> {
    let _bench = ctx.get::<Bench>()?;
    let logged = [(25.0, Some(true)), (60.0, Some(true)), (84.0, None)].map(|(setpoint, heater)| RampProfile { setpoint, heater });
    let times = SampleTimes {
        interval: Duration::from_secs(1),
        ..Default::default()
    };
    ctx.sample(RampProfile::stream(), &logged, times).await?;
    ctx.progress(1, 2, "Ramp to Target").await
}

async fn hold(ctx: &Context) -> Result<()> {
    let answer = ctx.ask("Is the Door Closed?", &["Yes", "No"]).await?;
    ctx.record(Door { closed: answer == "Yes" }).await?;
    ctx.sleep(Duration::from_millis(2500)).await?;
    ctx.progress(2, 2, "Hold").await
}

fn counter(window: &Window) -> Result<Vec<Counter>> {
    let samples = usize::try_from(window.count).map_err(|_| Error::Invalid("Read Counter: Shorten the Window".into()))?;
    Ok(vec![Counter { value: 1_152_921_504_606_847_975 }; samples])
}

async fn within_limit(ctx: &Context) -> Result<Vec<Check>> {
    // The Host Settles Every Stream Before Criteria, While a Step's Last Samples May Still Be on Their Way When It Ends.
    let stats = ctx.statistics(Temperature::celsius()).read().await?;
    let door = ctx.records(Door::record()).step(hold).last().await?;
    Ok(vec![
        Check {
            max: Some(ctx.get::<Bench>()?.limit.into()),
            unit: "°C".into(),
            ..Check::new("Peak Temperature", stats.max)
        },
        Check {
            equals: Some(true.into()),
            ..Check::new("Door Closed", door.closed)
        },
    ])
}

async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.log(Severity::Info, "Cleaned Up").await
}

/* === Tests === */
