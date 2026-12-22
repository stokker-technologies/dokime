/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Deterministic Heavy Observer Workload

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::device::{Bench, Supply};
use crate::records::charger;
use crate::{settings, suites};
use dokime::Result;
use dokime::documents::Document;
use dokime::operations;
use dokime::plugin::{Criterion, Handler, ObserverType, Schedule, Step, Template, TemplateParameters, Window, WindowObserver};
use dokime::templates::Context;

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.observers";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct ObserversParameters {
    #[dokime(label = "Capture Duration", unit = "s", default = 0.25, min = 0.001, max = 100)]
    duration_s: f64,
    #[dokime(label = "Iterations per Sample", default = 4096, min = 1, max = 65536)]
    iterations: u64,
}

#[derive(dokime::Stream)]
#[dokime(package = "obc", identifier = "samples", label = "Heavy Observer Output")]
pub struct Computation {
    #[dokime(label = "Sum")]
    pub value: f64,
}

/// The Frozen Case's Work per Sample, Stored Before Sampling Can Start.
struct Iterations(u64);

/// Spends the Case's Iterations on Every Sample, Then Advances the Bench by the Window.
#[derive(Default)]
pub struct ComputationObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for ComputationObserver {
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl WindowObserver for ComputationObserver {
    type Stream = Computation;

    async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<Vec<Computation>> {
        let iterations = ctx.get::<Iterations>()?.0;
        let mut rows = Vec::new();
        for sample in 0..window.count {
            let mut value = 0.0;
            for index in 1..=iterations {
                let angle = (window.sequence - 1 + sample) as f64 * 0.001 + index as f64;
                value += angle.sin().powi(2) / index as f64;
            }
            rows.push(Computation { value });
        }
        ctx.get::<Bench>()?.advance_by(window.count);
        Ok(rows)
    }
}

/* === Public Functions === */

pub fn template() -> Template {
    Template {
        identifier: "observers".into(),
        label: "Heavy Observers".into(),
        description: "Capture a deterministic compute-heavy observer workload to measure sampling under load.".into(),
        tags: vec!["bench".into(), "observers".into()],
        parameters: TemplateParameters::of::<ObserversParameters>(),
        records: charger::catalog(),
        observers: vec![ObserverType::window::<ComputationObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![Step {
            identifier: "capture".into(),
            ..Step::new("Capture Observer Output", capture)
        }],
        criteria: vec![Criterion {
            identifier: "captured".into(),
            ..Criterion::new("Observer Output Captured", captured)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(
            Document {
                identifier: format!("{TEMPLATE}.report"),
                ..Document::new("Heavy Observers")
            }
            .into(),
        ),
        ..Template::of::<()>()
    }
}
async fn initialize(ctx: &Context) -> Result<()> {
    ctx.set(Iterations(ctx.parameters::<ObserversParameters>()?.iterations));
    suites::open(ctx, Supply::default(), None).await
}
async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let samples = bench.samples_for(ctx.parameters::<ObserversParameters>()?.duration_s)?;
    suites::wait(ctx, &bench, samples).await
}
async fn captured(ctx: &Context) -> Result<bool> {
    Ok(ctx.statistics(Computation::value()).read().await?.is_some_and(|statistics| statistics.count > 0))
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
