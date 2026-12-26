/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Charger Protection: Step the Voltage Until the Overvoltage Latch Opens the Supply

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::{Arc, Mutex, PoisonError};

// Third Party Imports

// Local Imports
use crate::suites::{self, SimulationParameters, SupplyParameters};

use crate::device::Bench;
use crate::device::{Fault, Power};
use crate::records::charger::{self, Faulted, Initialized, Started, Stopped};
use crate::streams::measurement::{self, MeasurementObserver};
use dokime::documents::Document;
use dokime::plugin::{Criterion, Handler, ObserverType, Step, Template, TemplateParameters};
use dokime::templates::Context;
use dokime::{Record, Result, Severity};

/* === Constants === */

pub const TEMPLATE: &str = "obc.transient.overvoltage";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The supply, the steps that lead to the trip and the time spent on each.
#[derive(dokime::Parameters)]
struct OvervoltageParameters {
    #[dokime(flatten)]
    supply: SupplyParameters,
    #[dokime(label = "Voltage Steps", unit = "V", default = [230.0, 260.0, 290.0], min_items = 1, max_items = 16)]
    voltage_steps_v: Vec<f64>,
    #[dokime(label = "Observation Duration per Voltage Step", unit = "s", default = 0.02, min = 0.0001)]
    duration_s: f64,
    #[dokime(flatten)]
    simulation: SimulationParameters,
}

#[derive(Default)]
struct Outcome {
    initially_powered: bool,
    fault_observed: bool,
    restart_blocked: bool,
    tripped_at_step: u64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn template() -> Template {
    Template {
        identifier: "overvoltage".into(),
        label: "Overvoltage Protection".into(),
        description: "Step the voltage until the overvoltage latch opens the supply, then probe a restart.".into(),
        tags: vec!["device".into(), "protection".into()],
        parameters: TemplateParameters::of::<OvervoltageParameters>(),
        records: charger::catalog(),
        observers: vec![ObserverType::of::<MeasurementObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                identifier: "setup".into(),
                ..Step::new("Initialize and Start Charger", setup)
            },
            Step {
                identifier: "overload".into(),
                ..Step::new("Walk the Voltage Ladder", overload)
            },
            Step {
                identifier: "disconnect".into(),
                ..Step::new("Leave Charger Safely Disconnected", disconnect)
            },
        ],
        criteria: vec![Criterion {
            identifier: "latch".into(),
            description: "Passed once protection tripped on a voltage step and the latched charger refused to restart.".into(),
            ..Criterion::new("Overvoltage Disconnects and Prevents Restart", protected)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(document().into()),
        ..Template::of::<()>()
    }
}

pub fn document() -> Document {
    measurement::document(TEMPLATE, "Overvoltage Protection")
}

/* === Private Functions === */

async fn initialize(ctx: &Context) -> Result<()> {
    let parameters = ctx.parameters::<OvervoltageParameters>()?;
    suites::open(ctx, parameters.supply.into(), Some(parameters.simulation.sample_interval_s)).await?;
    ctx.set(Mutex::new(Outcome::default()));
    Ok(())
}

async fn setup(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let hold = bench.samples_for(ctx.parameters::<OvervoltageParameters>()?.duration_s)?;
    ctx.record(Initialized {}).await?;
    bench.start()?;
    ctx.record(Started {
        note: "Charger energized at the nominal voltage.".into(),
    })
    .await?;
    // Settle at the Nominal Load
    suites::wait(ctx, &bench, hold).await?;
    let initially_powered = bench.charger().power == Power::Running && bench.charger().reading(bench.now_s()).current_rms_a > 0.0;
    outcome(ctx)?.lock().unwrap_or_else(PoisonError::into_inner).initially_powered = initially_powered;
    Ok(())
}

async fn overload(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let parameters = ctx.parameters::<OvervoltageParameters>()?;
    let hold = bench.samples_for(parameters.duration_s)?;
    let initially_powered = outcome(ctx)?.lock().unwrap_or_else(PoisonError::into_inner).initially_powered;
    for (rung, voltage_v) in parameters.voltage_steps_v.into_iter().enumerate() {
        // Apply the Voltage; Protection Evaluates It at Once
        bench.set_voltage(voltage_v)?;
        let tripped = bench.fault() == Some(Fault::Overvoltage) && bench.charger().reading(bench.now_s()).current_rms_a == 0.0;
        bench.label(if tripped { "faulted" } else { "loaded" });
        suites::wait(ctx, &bench, hold).await?;
        if initially_powered && tripped {
            ctx.record(Faulted { fault: Fault::Overvoltage.name().into() }).await?;
            let shared = outcome(ctx)?;
            let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
            shared.fault_observed = true;
            shared.tripped_at_step = rung as u64 + 1;
            break;
        }
    }
    // Probe a Restart While Latched
    let restart_blocked = bench.charger().start(bench.now_s()).is_err();
    bench.stop();
    ctx.log(Severity::Info, format!("Restart Blocked While Latched: {restart_blocked}")).await?;
    outcome(ctx)?.lock().unwrap_or_else(PoisonError::into_inner).restart_blocked = restart_blocked;
    Ok(())
}

async fn disconnect(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let hold = bench.samples_for(ctx.parameters::<OvervoltageParameters>()?.duration_s)?;
    bench.label("disconnected");
    suites::wait(ctx, &bench, hold).await?;
    bench.stop();
    let latched = bench.charger().power == Power::Faulted;
    let record = {
        let outcome = outcome(ctx)?;
        let outcome = outcome.lock().unwrap_or_else(PoisonError::into_inner);
        Stopped {
            accepted: outcome.fault_observed && outcome.restart_blocked && latched,
            tripped_at_step: outcome.tripped_at_step,
        }
    };
    ctx.record(record).await?;
    Ok(())
}

async fn protected(ctx: &Context) -> Result<bool> {
    Ok(ctx.records(Stopped::record()).last_or_none().await?.is_some_and(|stopped| stopped.accepted))
}

async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    ctx.log(Severity::Info, "Charger Resources Released").await
}

fn outcome(ctx: &Context) -> Result<Arc<Mutex<Outcome>>> {
    ctx.get::<Mutex<Outcome>>()
}

/* === Tests === */
