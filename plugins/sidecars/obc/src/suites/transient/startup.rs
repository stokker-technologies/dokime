/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Charger Start-Up: Energize the Supply, Inspect the Charger, Observe Settling

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs;
use std::sync::{Mutex, PoisonError};

// Third Party Imports

// Local Imports
use crate::device::Bench;
use crate::prompts::inspection::{CHECK, inspect};
use crate::records::charger::{self, Completed, Initialized, Started};
use crate::settings;
use crate::streams::measurement::{self, MeasurementObserver};
use crate::suites::{self, SimulationParameters, SupplyParameters, attach, sample_count};
use dokime::documents::Document;
use dokime::plugin::{Criterion, Handler, ObserverType, Step, Template, TemplateParameters};
use dokime::templates::Context;
use dokime::{Error, Record, Result, Severity};

/* === Constants === */

pub const TEMPLATE: &str = "obc.transient.startup";
pub const CHECKPOINT: &str = "obc.transient.startup.checkpoint";

// The Largest Reference Image the Evidence Step Attaches.
const MOST_IMAGE_BYTES: u64 = 4 * 1024 * 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The supply, the observation window and what the procedure attaches.
#[derive(dokime::Parameters)]
struct StartupParameters {
    #[dokime(flatten)]
    supply: SupplyParameters,
    #[dokime(label = "Observation Duration", unit = "s", default = 0.02, min = 0.0001)]
    duration_s: f64,
    #[dokime(flatten)]
    simulation: SimulationParameters,
    #[dokime(label = "Attach Measurement Summary", default = true)]
    emit_artifact: bool,
    #[dokime(label = "Attach reference.png From the Image Directory", default = false)]
    attach_reference: bool,
    #[dokime(label = "Pace Samples in Real Time", default = false)]
    realtime: bool,
    #[dokime(label = "Observe Until Stopped", default = false)]
    continuous: bool,
}

/// The point at which the operator inspected the trace.
#[derive(dokime::Record)]
#[dokime(package = "obc", label = "Inspection Checkpoint")]
pub struct Checkpoint {
    #[dokime(label = "Sample")]
    pub sample_index: u64,
    #[dokime(label = "Prompt")]
    pub prompt_type: String,
}

/// The Operator's Inspection, Carried From the Prompt to the Evidence Step.
#[derive(Default)]
struct Decision {
    accepted: bool,
    action: String,
    note: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub fn template() -> Template {
    Template {
        identifier: "startup".into(),
        label: "Start-Up Sequence".into(),
        description: "Measure the AC start-up inrush, inspect the charger, then observe settling.".into(),
        tags: vec!["device".into(), "startup".into()],
        parameters: TemplateParameters::of::<StartupParameters>(),
        records: charger::catalog().into_iter().chain([Checkpoint::record().into()]).collect(),
        prompts: crate::prompts::catalog().into(),
        observers: vec![ObserverType::of::<MeasurementObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                identifier: "setup".into(),
                ..Step::new("Initialize and Start Charger", setup)
            },
            Step {
                identifier: "inrush".into(),
                ..Step::new("Measure Start-Up Inrush", inrush)
            },
            Step {
                identifier: "inspection".into(),
                ..Step::new("Inspect Powered Charger", inspection)
            },
            Step {
                identifier: "settle".into(),
                ..Step::new("Observe Settling and Attach Evidence", settle)
            },
        ],
        criteria: vec![Criterion {
            identifier: "acceptance".into(),
            description: "Passed once the trace is unfaulted and, for a bounded run, the operator accepted it.".into(),
            ..Criterion::new("Start-Up Trace and Operator Inspection", accepted)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(document().into()),
        ..Template::of::<()>()
    }
}

pub fn document() -> Document {
    measurement::document(TEMPLATE, "Start-Up Sequence")
}

/* === Private Functions === */

async fn initialize(ctx: &Context) -> Result<()> {
    // Open the Bench With the Model Advancing Per Sample or With the Host Clock
    let parameters = ctx.parameters::<StartupParameters>()?;
    let step_s = if parameters.realtime { None } else { Some(parameters.simulation.sample_interval_s) };
    suites::open(ctx, parameters.supply.into(), step_s).await?;
    ctx.set(Mutex::new(Decision::default()));
    ctx.log(Severity::Info, "Charger Initialized").await
}

async fn setup(ctx: &Context) -> Result<()> {
    ctx.record(Initialized {}).await?;
    // Energize the Supply at the Current Model Time
    let bench = ctx.get::<Bench>()?;
    let supply = bench.start()?;
    let duration_s = ctx.parameters::<StartupParameters>()?.duration_s;
    let note = format!("Energized at {} V RMS Into {} Ω for {duration_s} s.", supply.voltage_rms_v, supply.load_ohm);
    ctx.log(Severity::Info, note.clone()).await?;
    ctx.record(Started { note }).await?;
    Ok(())
}

async fn inrush(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let parameters = ctx.parameters::<StartupParameters>()?;
    let total = bench.samples_for(parameters.duration_s)?;
    let checkpoint = (total / 2).max(1);
    bench.sequence(checkpoint, total);
    if parameters.continuous {
        // Observe Until a Host Stop Cancels the Step
        loop {
            suites::wait(ctx, &bench, total).await?;
            let produced = bench.index();
            ctx.progress(produced, produced, "Observing Continuously").await?;
        }
    }
    let produced = bench.index();
    suites::wait(ctx, &bench, checkpoint.saturating_sub(produced)).await?;
    ctx.progress(checkpoint, total, "Measuring Start-Up Inrush").await
}

async fn inspection(ctx: &Context) -> Result<()> {
    let produced = ctx.get::<Bench>()?.index();
    ctx.record(Checkpoint {
        sample_index: produced,
        prompt_type: CHECK.into(),
    })
    .await?;
    // Ask for Operator Inspection
    let answer = inspect(ctx, CHECK, "Charger Status Indicator Steady").await?;
    ctx.log(Severity::Info, format!("Inspection Answered: {}", answer.action)).await?;
    let decision = ctx.get::<Mutex<Decision>>()?;
    let mut decision = decision.lock().unwrap_or_else(PoisonError::into_inner);
    *decision = Decision {
        accepted: answer.accepted,
        action: answer.action,
        note: answer.note,
    };
    Ok(())
}

async fn settle(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let parameters = ctx.parameters::<StartupParameters>()?;
    let total = bench.samples_for(parameters.duration_s)?;
    let (accepted, action, note) = {
        let decision = ctx.get::<Mutex<Decision>>()?;
        let decision = decision.lock().unwrap_or_else(PoisonError::into_inner);
        (decision.accepted, decision.action.clone(), decision.note.clone())
    };
    if accepted {
        let produced = bench.index();
        suites::wait(ctx, &bench, total.saturating_sub(produced)).await?;
        ctx.progress(total, total, "Observing Settling").await?;
    }
    let produced = bench.index();
    let supply = bench.charger().supply;
    let unfaulted = bench.fault().is_none();
    let step_s = bench.step_s();
    ctx.record(Completed {
        sample_count: produced,
        prompt_action: action.clone(),
        operator_note: note.clone(),
        accepted: accepted && unfaulted,
    })
    .await?;
    if parameters.emit_artifact {
        // Attach the Measurement Summary
        let summary = serde_json::json!({
            "supply": {
                "voltage_rms_v": supply.voltage_rms_v,
                "load_ohm": supply.load_ohm,
                "frequency_hz": supply.frequency_hz,
                "reactance_ohm": supply.reactance_ohm,
                "current_limit_a": supply.current_limit_a,
            },
            "sample_count": produced,
            "duration_s": produced as f64 * step_s,
            "prompt_action": action,
            "operator_note": note,
            "accepted": accepted,
        });
        attach(ctx, "startup-summary.json", "application/json", &serde_json::to_vec_pretty(&summary).unwrap_or_default()).await?;
    }
    if parameters.attach_reference {
        // Attach the Installed Reference Image
        let path = settings::images_directory(ctx).await?.join("reference.png");
        let size = fs::metadata(&path)
            .map_err(|error| Error::Invalid(format!("Attach Reference Image: Place reference.png in {}: {error}", path.display())))?
            .len();
        if size > MOST_IMAGE_BYTES {
            return Err(Error::Invalid("Attach Reference Image: Reduce reference.png to at Most 4 MiB".into()));
        }
        let bytes = fs::read(&path).map_err(|error| Error::Invalid(format!("Attach Reference Image: {error}")))?;
        attach(ctx, "reference.png", "image/png", &bytes).await?;
    }
    Ok(())
}

async fn accepted(ctx: &Context) -> Result<bool> {
    let bench = ctx.get::<Bench>()?;
    let unfaulted = bench.fault().is_none();
    let parameters = ctx.parameters::<StartupParameters>()?;
    if parameters.continuous {
        return Ok(unfaulted && sample_count(ctx).await? > 0);
    }
    let Some(completed) = ctx.records(Completed::record()).last_or_none().await? else {
        return Ok(false);
    };
    // Check / Number of Saved Rows and Operator Acceptance
    let total = bench.samples_for(parameters.duration_s)?;
    Ok(sample_count(ctx).await? >= total && completed.accepted)
}

async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    ctx.log(Severity::Info, "Charger Resources Released").await
}

/* === Tests === */
