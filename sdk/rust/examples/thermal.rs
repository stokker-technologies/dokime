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
use dokime::model::Section;
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::Context;
use dokime::{Card, Document, EvidenceCard, Metadata, Plot, PlotKind, Severity, card, value};
use dokime::{SettingDeclaration, SettingValue, setting_value};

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
#[dokime(package = "thermal")]
struct LoadParameters {
    burst: bool,
}

#[derive(dokime::Row)]
#[dokime(package = "thermal")]
struct Temperature {
    celsius: f64,
}

#[derive(dokime::Parameters)]
#[dokime(package = "thermal")]
struct Parameters {
    limit: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "thermal")]
struct Door {
    closed: bool,
}

#[derive(dokime::Row)]
#[dokime(package = "thermal")]
struct Counter {
    value: u64,
}

// One Window of the Counter, One Value per Sample.
#[derive(dokime::Message)]
#[dokime(package = "thermal")]
struct CounterColumns {
    value: Vec<u64>,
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

impl Sampling for TemperatureObserver {
    type Row = Temperature;
    const IDENTIFIER: Option<&'static str> = Some("temperature");
    const LABEL: Option<&'static str> = Some("Temperature [°C]");
}

impl Observer for TemperatureObserver {
    async fn sample(&mut self, _: &operations::Context) -> Result<Temperature> {
        self.celsius += (84.0 - self.celsius) * 0.25;
        Ok(Temperature { celsius: self.celsius })
    }
}

impl Sampling for CounterObserver {
    type Row = Counter;
    const IDENTIFIER: Option<&'static str> = Some("counter");
    const LABEL: Option<&'static str> = Some("Exact Counter");
    const INTERVAL: Duration = Duration::from_millis(1);
}

impl WindowObserver for CounterObserver {
    type Columns = CounterColumns;

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<CounterColumns> {
        counter(window)
    }
}

impl Sampling for Burst {
    type Row = Counter;
    const LABEL: Option<&'static str> = Some("Single-Stream Ceiling");
    const INTERVAL: Duration = Duration::from_millis(1);
    const INTERVAL_SETTING: &'static str = "load_interval";
}

impl WindowObserver for Burst {
    type Columns = CounterColumns;

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<CounterColumns> {
        counter(window)
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let plot = Plot {
        metadata: Some(Metadata {
            identifier: "thermal.temperature.plot".into(),
            label: "Temperature".into(),
            ..Default::default()
        }),
        kind: PlotKind::TimeSeries as i32,
        traces: vec![dokime::Trace {
            y: Some(TemperatureObserver::field("celsius")),
            ..Default::default()
        }],
        unit: "°C".into(),
        ..Default::default()
    };
    let template = Template::of::<CycleTestTemplate>()
        .label("Thermal Cycle")
        .parameters(Parameters { limit: 85.0 })
        .initialize(initialize)
        .step(
            Step::new("Ramp to Target", ramp)
                .identifier("ramp")
                .policy(OperationPolicy {
                    retries: Some(RetryPolicy {
                        total_attempts: 3,
                        initial: Some(prost_types::Duration { seconds: 0, nanos: 100_000_000 }),
                        maximum: None,
                        deterministic_jitter: false,
                    }),
                    ..Default::default()
                })
                .replay_safe(),
        )
        .step(Step::new("Hold", hold).identifier("hold"))
        .criterion(Criterion::new("Temperature Within Limit", within_limit).identifier("within_limit"))
        .cleanup(cleanup)
        .uses_observer::<TemperatureObserver>()
        .uses_observer::<CounterObserver>()
        .document(Document::new("Thermal Report").id("thermal.report").section(
            Section::new("Evidence").id("thermal.evidence").plot(plot).card(Card {
                metadata: Some(Metadata {
                    identifier: "thermal.records".into(),
                    label: "Records".into(),
                    ..Default::default()
                }),
                body: Some(card::Body::Evidence(EvidenceCard::Records as i32)),
                ..Default::default()
            }),
        ));
    let mut load = Template::of::<LoadTestTemplate>()
        .label("Thermal Load")
        .parameters(LoadParameters { burst: false })
        .initialize(async |ctx: &Context| ctx.progress(0, 1, "Hold").await)
        .step(Step::new("Hold", load_hold).identifier("hold"))
        .materialize(|mut case, parameters| {
            let burst = matches!(parameters.get("burst").and_then(|value| value.kind.as_ref()), Some(value::Kind::Boolean(true)));
            case.streams.retain(|stream| stream.ends_with(".burst") == burst);
            Ok(case)
        });
    let mut plugin = Plugin::of::<ThermalPlugin>("1.0.0").observer::<TemperatureObserver>().window_observer::<CounterObserver>();
    for index in 0..128 {
        let channel = format!("thermal.channel_{index:03}");
        plugin = plugin.window_observer_as(&channel, format!("Channel {index:03}"), CounterObserver::default);
        load = load.uses_stream(channel);
    }
    load = load.uses_observer::<Burst>();
    let plugin = plugin
        .window_observer::<Burst>()
        .record(Record::<Door>::new("door", "Door Check"))
        .operation(Operation::new("thermal.echo", Visibility::Public, echo))
        .setting(SettingDeclaration {
            minimum: None,
            maximum: None,
            name: "load_interval".into(),
            title: "Load Interval".into(),
            description: String::new(),
            default: Some(SettingValue {
                value: Some(setting_value::Value::Duration(prost_types::Duration { seconds: 0, nanos: 1_000_000 })),
            }),
            ..Default::default()
        })
        .suite(Suite::of::<ThermalSuite>().identifier("thermal.thermal").template(template).template(load));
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
    ctx.progress(1, 2, "Ramp to Target").await
}

async fn hold(ctx: &Context) -> Result<()> {
    let answer = ctx.prompt("Is the Door Closed?", &["Yes", "No"]).await?;
    ctx.record(&Record::<Door>::new("door", "Door Check"), Door { closed: answer == "Yes" }).await?;
    ctx.sleep(Duration::from_millis(2500)).await?;
    ctx.progress(2, 2, "Hold").await
}

fn counter(window: &Window) -> Result<CounterColumns> {
    let samples = usize::try_from(window.count).map_err(|_| Error::Invalid("Read Counter: Shorten the Window".into()))?;
    Ok(CounterColumns {
        value: vec![1_152_921_504_606_847_975; samples],
    })
}

async fn within_limit(ctx: &Context) -> Result<bool> {
    let stats =
        ctx.statistics("temperature", "celsius", "hold").await?.ok_or_else(|| Error::Invalid("Read Statistics: Missing Payload".into()))?;
    let closed = ctx.records(&Record::<Door>::new("door", "Door Check")).step(hold).last_or_none().await?.is_some_and(|door| door.closed);
    Ok(stats.count > 0
        && matches!(stats.max.as_ref().and_then(|value| value.kind.as_ref()), Some(value::Kind::Number(value)) if *value <= ctx.get::<Bench>()?.limit)
        && closed)
}

async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.log(Severity::Info, "Cleaned Up").await
}

/* === Tests === */
