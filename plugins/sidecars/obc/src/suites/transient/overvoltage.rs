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
use crate::suites::{self, read_supply, supply, timing};

use crate::device::Bench;
use crate::device::{Fault, Power};
use crate::records::charger::{self, Faulted, Initialized, Started, Stopped};
use crate::streams::measurement;
use dokime::documents::Document;
use dokime::parameters::Numbers;
use dokime::plugin::{Criterion, Handler, Step, Template};
use dokime::templates::Context;
use dokime::{Result, Severity};

/* === Constants === */

pub const TEMPLATE: &str = "obc.transient.overvoltage";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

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
    let steps = Numbers {
        unit: "V".into(),
        values: vec![230.0, 260.0, 290.0],
        min_items: Some(1),
        max_items: Some(16),
        ..Numbers::new("voltage_steps_v", "Voltage Steps")
    };
    Template {
        id: "overvoltage".into(),
        label: "Overvoltage Protection".into(),
        description: "Step the voltage until the overvoltage latch opens the supply, then probe a restart.".into(),
        tags: vec!["device".into(), "protection".into()],
        parameters: supply().into_iter().chain([steps.into()]).chain(timing("Observation Duration per Voltage Step", 0.02)).collect(),
        records: charger::catalog(),
        streams: vec![measurement::catalog()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                id: "setup".into(),
                ..Step::new("Initialize and Start Charger", setup)
            },
            Step {
                id: "overload".into(),
                ..Step::new("Walk the Voltage Ladder", overload)
            },
            Step {
                id: "disconnect".into(),
                ..Step::new("Leave Charger Safely Disconnected", disconnect)
            },
        ],
        criteria: vec![Criterion {
            id: "latch".into(),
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
    suites::open(ctx, read_supply(ctx)?, Some(ctx.parameter("sample_interval_s")?)).await?;
    ctx.set(Mutex::new(Outcome::default()));
    Ok(())
}

async fn setup(ctx: &Context) -> Result<()> {
    let initialized = charger::initialized();
    let started = charger::started();
    let bench = ctx.get::<Bench>()?;
    let hold = bench.samples_for(ctx.parameter("duration_s")?)?;
    ctx.record(&initialized, Initialized {}).await?;
    bench.start()?;
    ctx.record(
        &started,
        Started {
            note: "Charger energized at the nominal voltage.".into(),
        },
    )
    .await?;
    // Settle at the Nominal Load
    suites::wait(ctx, &bench, hold).await?;
    let initially_powered = bench.charger().power == Power::Running && bench.charger().reading(bench.now_s()).current_rms_a > 0.0;
    outcome(ctx)?.lock().unwrap_or_else(PoisonError::into_inner).initially_powered = initially_powered;
    Ok(())
}

async fn overload(ctx: &Context) -> Result<()> {
    let faulted = charger::faulted();
    let bench = ctx.get::<Bench>()?;
    let hold = bench.samples_for(ctx.parameter("duration_s")?)?;
    let ladder: Vec<f64> = ctx.parameter("voltage_steps_v")?;
    let initially_powered = outcome(ctx)?.lock().unwrap_or_else(PoisonError::into_inner).initially_powered;
    for (rung, voltage_v) in ladder.into_iter().enumerate() {
        // Apply the Voltage; Protection Evaluates It at Once
        bench.set_voltage(voltage_v)?;
        let tripped = bench.fault() == Some(Fault::Overvoltage) && bench.charger().reading(bench.now_s()).current_rms_a == 0.0;
        bench.label(if tripped { "faulted" } else { "loaded" });
        suites::wait(ctx, &bench, hold).await?;
        if initially_powered && tripped {
            ctx.record(&faulted, Faulted { fault: Fault::Overvoltage.name().into() }).await?;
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
    let stopped = charger::stopped();
    let bench = ctx.get::<Bench>()?;
    let hold = bench.samples_for(ctx.parameter("duration_s")?)?;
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
    ctx.record(&stopped, record).await?;
    Ok(())
}

async fn protected(ctx: &Context) -> Result<bool> {
    let stopped = charger::stopped();
    Ok(charger::last(ctx, &stopped).await?.is_some_and(|stopped| stopped.accepted))
}

async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    ctx.log(Severity::Info, "Charger Resources Released").await
}

fn outcome(ctx: &Context) -> Result<Arc<Mutex<Outcome>>> {
    ctx.get::<Mutex<Outcome>>()
}

/* === Tests === */
