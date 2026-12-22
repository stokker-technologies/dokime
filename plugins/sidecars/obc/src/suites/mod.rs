/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Charger Suites: One Folder Entry per Procedure Family

/* === Modules === */

pub mod benchmark;
pub mod soak;
pub mod steady_state;
pub mod transient;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::device::Bench;
use crate::device::Supply;
use crate::settings;
use crate::streams::measurement::Measurement;
use dokime::Error;
use dokime::operations;
use dokime::plugin::Suite;
use dokime::templates::{Context, TraceabilitySetOptions};
use dokime::{Result, Value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The AC supply every charger procedure applies, with nominal defaults.
#[derive(dokime::Parameters)]
pub struct SupplyParameters {
    #[dokime(label = "AC RMS Voltage", unit = "V", default = 230.0, min = 0, max = 300)]
    pub ac_voltage_v: f64,
    #[dokime(label = "Load Resistance", unit = "ohm", default = 100.0, min = 0.1)]
    pub load_ohm: f64,
    #[dokime(label = "Load Reactance", unit = "ohm", default = 0.0)]
    pub reactance_ohm: f64,
    #[dokime(label = "Supply Frequency", unit = "Hz", default = 50.0, min = 1, max = 1000)]
    pub frequency_hz: f64,
    #[dokime(label = "RMS Current Limit", unit = "A", default = 5.0, min = 0.001)]
    pub current_limit_a: f64,
}

/// The model time between two samples.
#[derive(dokime::Parameters)]
pub struct SimulationParameters {
    #[dokime(label = "Simulation Sample Interval", unit = "s", default = 0.001, min = 0.0001, max = 1)]
    pub sample_interval_s: f64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl From<SupplyParameters> for Supply {
    fn from(parameters: SupplyParameters) -> Self {
        Self {
            voltage_rms_v: parameters.ac_voltage_v,
            load_ohm: parameters.load_ohm,
            frequency_hz: parameters.frequency_hz,
            reactance_ohm: parameters.reactance_ohm,
            current_limit_a: parameters.current_limit_a,
            ..Self::default()
        }
    }
}

/* === Public Functions === */

pub fn catalog() -> [Suite; 4] {
    [steady_state::suite(), transient::suite(), benchmark::suite(), soak::suite()]
}

/// Publish the Execution Bench Before Reading Settings Because Sampling Can Start During the Read.
pub async fn open(ctx: &Context, supply: Supply, step_s: Option<f64>) -> Result<()> {
    ctx.set(Bench::new(supply, step_s)?);
    let interval = settings::sample_interval(ctx).await?;
    ctx.get::<Bench>()?.configure_interval(interval, step_s.is_none());
    Ok(())
}

/// Wait for Samples Due on the Host Clock; Each Sleep Settles Its Due Windows.
pub async fn wait(ctx: &Context, bench: &Bench, samples: u64) -> Result<()> {
    let target = bench.index() + samples;
    loop {
        let remaining = target.saturating_sub(bench.index());
        if remaining == 0 {
            return Ok(());
        }
        let count = u32::try_from(remaining).map_err(|_| Error::Invalid("Wait for Samples: Shorten the Run".into()))?;
        let duration = bench.interval().checked_mul(count).ok_or_else(|| Error::Invalid("Wait for Samples: Shorten the Run".into()))?;
        ctx.sleep(duration).await?;
    }
}

/// Whether an Observer Samples for an Execution; the Host Grants Execution Windows Only for Its Case Streams.
pub fn captures(ctx: &operations::Context) -> bool {
    !ctx.execution_id().is_empty()
}

/// The Captured Charger Samples, From Saved Evidence.
pub async fn sample_count(ctx: &Context) -> Result<u64> {
    let statistics = ctx.statistics(Measurement::voltage_v()).read().await?;
    Ok(statistics.map_or(0, |statistics| statistics.count))
}

/// Upload Bytes Into This Execution's Scope and Attach Them as a Named Artifact.
pub async fn attach(ctx: &Context, filename: &str, content_type: &str, bytes: &[u8]) -> Result<()> {
    ctx.artifact(filename, bytes.to_vec(), content_type).await?;
    Ok(())
}

/// Replace One Execution Traceability Entry at Its Current Revision, Shown Under the Device or Bench Section.
pub async fn trace(ctx: &Context, id: &str, label: &str, value: Value, unit: &str, source: &str) -> Result<()> {
    let section = if source == "bench" { "Bench" } else { "Device" };
    let options = TraceabilitySetOptions {
        label: label.into(),
        source: source.into(),
        unit: unit.into(),
        section: section.into(),
        ..Default::default()
    };
    ctx.traceability_with(id, value, options).await
}

/* === Private Functions === */

/* === Tests === */
