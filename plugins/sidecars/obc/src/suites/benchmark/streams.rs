/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Many Independent Charger Module Streams

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::f64::consts::TAU;

// Third Party Imports

// Local Imports
use crate::records::charger;
use crate::suites;

use crate::device::Bench;
use crate::device::{Charger, Power, Supply};
use crate::settings;
use dokime::documents::Document;
use dokime::operations;
use dokime::plugin::{Criterion, Handler, ObserverType, Schedule, Step, Template, TemplateParameters, Window, WindowObserver};
use dokime::templates::Context;
use dokime::{Named, Result, Row, Severity};

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.streams";

/// Power Modules in the Charger Under Test.
pub const MODULES: usize = 64;

// Each Module Shares the Charger's Input Equally.
const SHARE: f64 = 1.0 / MODULES as f64;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct StreamsParameters {
    #[dokime(label = "Capture Duration", unit = "s", default = 0.25, min = 0.001, max = 3600)]
    duration_s: f64,
}

/// One power module's telemetry at one instant; each module feeds a stream of its own.
#[derive(dokime::Stream)]
#[dokime(package = "obc")]
pub struct ModuleTelemetry {
    #[dokime(label = "AC Voltage", unit = "V")]
    pub ac_voltage_v: f64,
    #[dokime(label = "AC Current", unit = "A")]
    pub ac_current_a: f64,
    #[dokime(label = "Input Power", unit = "W")]
    pub input_power_w: f64,
    #[dokime(label = "Power Factor")]
    pub power_factor: f64,
    #[dokime(label = "DC Voltage", unit = "V")]
    pub dc_voltage_v: f64,
    #[dokime(label = "DC Current", unit = "A")]
    pub dc_current_a: f64,
    #[dokime(label = "Output Power", unit = "W")]
    pub output_power_w: f64,
    #[dokime(label = "Efficiency", unit = "%")]
    pub efficiency_percent: f64,
    #[dokime(label = "Heatsink Temperature", unit = "°C")]
    pub heatsink_c: f64,
    #[dokime(label = "Switching Frequency", unit = "kHz")]
    pub switching_khz: f64,
}

/// One Power Module's Telemetry, Each Sample Read From the Charger at Its Own Model Time.
pub struct ModuleObserver {
    module: usize,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for ModuleObserver {
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl WindowObserver for ModuleObserver {
    type Stream = ModuleTelemetry;

    async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<Vec<ModuleTelemetry>> {
        if !suites::captures(ctx) {
            return Ok((0..window.count).map(|_| ModuleTelemetry::default()).collect());
        }
        let bench = ctx.get::<Bench>()?;
        let charger = bench.charger();
        // Sample `i` of a Window Is the Model's Sample `sequence - 1 + i`, Whatever Order Streams Answer In
        let reading = |index| telemetry(&charger, self.module, bench.time_s(window.sequence - 1 + index));
        let rows = (0..window.count).map(reading).collect();
        if self.module == 0 {
            bench.advance_by(window.count);
        }
        Ok(rows)
    }
}

/* === Public Functions === */

/// One Window Observer per Module Stream.
pub fn observers() -> impl Iterator<Item = ObserverType> {
    (0..MODULES).map(|module| ObserverType::window_named(stream(module), move || ModuleObserver { module }))
}

pub fn template() -> Template {
    Template {
        identifier: "streams".into(),
        label: "Module Array Capture".into(),
        description: "Capture sixty-four independent module streams at full sample rate.".into(),
        tags: vec!["bench".into()],
        parameters: TemplateParameters::of::<StreamsParameters>(),
        records: charger::catalog(),
        streams: (0..MODULES).map(|module| stream(module).into()).collect(),
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                identifier: "energize".into(),
                ..Step::new("Energize Module Array", energize)
            },
            Step {
                identifier: "capture".into(),
                ..Step::new("Capture Module Telemetry", capture)
            },
        ],
        criteria: vec![Criterion {
            identifier: "captured".into(),
            description: "Passed once every declared module stream contains captured telemetry.".into(),
            ..Criterion::new("Module Streams Captured", captured)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(
            Document {
                identifier: format!("{TEMPLATE}.report"),
                ..Document::new("Stream Capture")
            }
            .into(),
        ),
        ..Template::of::<()>()
    }
}

/* === Private Functions === */

async fn initialize(ctx: &Context) -> Result<()> {
    suites::open(ctx, Supply::default(), None).await
}

async fn energize(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    bench.start()?;
    bench.label("capture");
    Ok(())
}

async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let samples = bench.samples_for(ctx.parameters::<StreamsParameters>()?.duration_s)?;
    suites::wait(ctx, &bench, samples).await?;
    ctx.log(Severity::Info, format!("Captured {samples} Samples per Module")).await
}

async fn captured(ctx: &Context) -> Result<bool> {
    for module in 0..MODULES {
        let count =
            ctx.statistics(stream(module).field(ModuleTelemetry::ac_voltage_v())).read().await?.map_or(0, |statistics| statistics.count);
        if count == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

async fn cleanup(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    bench.stop();
    ctx.log(Severity::Info, "Module Array De-Energized").await
}

fn stream(module: usize) -> Named<ModuleTelemetry> {
    ModuleTelemetry::named(format!("Module {} Telemetry", module + 1), format!("module_{:02}", module + 1))
}

fn telemetry(charger: &Charger, module: usize, at_s: f64) -> ModuleTelemetry {
    let reading = charger.reading(at_s);
    let running = charger.power == Power::Running;
    let offset = module as f64;
    let input_power_w = reading.input_power_w * SHARE;
    let efficiency = if running { 0.94 - 0.002 * offset } else { 0.0 };
    let output_power_w = input_power_w * efficiency;
    let ripple = (TAU * (reading.frequency_hz * 2.0) * at_s + offset).sin();
    ModuleTelemetry {
        ac_voltage_v: reading.voltage_rms_v,
        ac_current_a: reading.current_rms_a * SHARE,
        input_power_w,
        power_factor: if running { reading.phase_deg.to_radians().cos() } else { 0.0 },
        dc_voltage_v: if running { reading.dc_voltage_v + 1.5 * ripple } else { 0.0 },
        dc_current_a: if running { output_power_w / reading.dc_voltage_v } else { 0.0 },
        output_power_w,
        efficiency_percent: efficiency * 100.0,
        heatsink_c: 25.0 + offset * 0.8 + if running { 15.0 * (1.0 - (-at_s / 0.1).exp()) } else { 0.0 },
        switching_khz: if running { 100.0 + offset * 0.5 + 0.2 * ripple } else { 0.0 },
    }
}

/* === Tests === */
