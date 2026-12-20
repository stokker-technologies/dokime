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
use dokime::Error;
use dokime::operations;
use dokime::parameters::Number;
use dokime::plugin::Suite;
use dokime::templates::{Context, TraceabilitySetOptions};
use dokime::{Parameter, Result, Value};

/* === Constants === */

// Bench Bounds for Simulated Durations and Model Sample Intervals.
const SHORTEST_S: f64 = 0.0001;
const FINEST_STEP_S: f64 = 0.0001;
const COARSEST_STEP_S: f64 = 1.0;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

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

/// The AC Supply Every Charger Procedure Applies, With Nominal Defaults.
pub fn supply() -> Vec<Parameter> {
    vec![
        Number {
            unit: "V".into(),
            default: Some(230.0),
            min: Some(0.0),
            max: Some(300.0),
            ..Number::new("ac_voltage_v", "AC RMS Voltage")
        }
        .into(),
        Number {
            unit: "ohm".into(),
            default: Some(100.0),
            min: Some(0.1),
            ..Number::new("load_ohm", "Load Resistance")
        }
        .into(),
        Number {
            unit: "ohm".into(),
            default: Some(0.0),
            ..Number::new("reactance_ohm", "Load Reactance")
        }
        .into(),
        Number {
            unit: "Hz".into(),
            default: Some(50.0),
            min: Some(1.0),
            max: Some(1000.0),
            ..Number::new("frequency_hz", "Supply Frequency")
        }
        .into(),
        Number {
            unit: "A".into(),
            default: Some(5.0),
            min: Some(0.001),
            ..Number::new("current_limit_a", "RMS Current Limit")
        }
        .into(),
    ]
}

/// The Observation Window and Model Sample Interval of a Charger Procedure.
pub fn timing(duration_label: &str, duration_s: f64) -> [Parameter; 2] {
    [
        Number {
            unit: "s".into(),
            default: Some(duration_s),
            min: Some(SHORTEST_S),
            ..Number::new("duration_s", duration_label)
        }
        .into(),
        Number {
            unit: "s".into(),
            default: Some(0.001),
            min: Some(FINEST_STEP_S),
            max: Some(COARSEST_STEP_S),
            ..Number::new("sample_interval_s", "Simulation Sample Interval")
        }
        .into(),
    ]
}

/// Read the Supply Parameters of the Frozen Case.
pub fn read_supply(ctx: &Context) -> Result<Supply> {
    Ok(Supply {
        voltage_rms_v: ctx.parameter("ac_voltage_v")?,
        load_ohm: ctx.parameter("load_ohm")?,
        frequency_hz: ctx.parameter("frequency_hz")?,
        reactance_ohm: ctx.parameter("reactance_ohm")?,
        current_limit_a: ctx.parameter("current_limit_a")?,
        ..Supply::default()
    })
}

/// The Measured Sample Count of a Stream, From Saved Evidence.
pub async fn sample_count(ctx: &Context, stream: &str) -> Result<u64> {
    let statistics = ctx.statistics(stream, "voltage_v").read().await?;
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
