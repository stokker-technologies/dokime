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
use dokime::documents::Document;
use dokime::operations;
use dokime::parameters::{Count, Number};
use dokime::plugin::{Criterion, Handler, Sampling, Step, Template, TemplateStream, Window, WindowObserver};
use dokime::templates::Context;
use dokime::{Parameter, Result};

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.observers";

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Row)]
#[dokime(package = "obc")]
pub struct Computation {
    pub value: f64,
}
#[derive(dokime::Message)]
#[dokime(package = "obc")]
pub struct ComputationColumns {
    pub value: Vec<f64>,
}

/// The Frozen Case's Work per Sample, Stored Before Sampling Can Start.
struct Iterations(u64);

/// Spends the Case's Iterations on Every Sample, Then Advances the Bench by the Window.
#[derive(Default)]
pub struct ComputationObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for ComputationObserver {
    type Row = Computation;
    const IDENTIFIER: Option<&'static str> = Some("samples");
    const LABEL: Option<&'static str> = Some("Heavy Observer Output");
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl WindowObserver for ComputationObserver {
    type Columns = ComputationColumns;

    async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<ComputationColumns> {
        let iterations = ctx.get::<Iterations>()?.0;
        let mut value = Vec::new();
        for sample in 0..window.count {
            let mut sum = 0.0;
            for index in 1..=iterations {
                let angle = (window.sequence - 1 + sample) as f64 * 0.001 + index as f64;
                sum += angle.sin().powi(2) / index as f64;
            }
            value.push(sum);
        }
        ctx.get::<Bench>()?.advance_by(window.count);
        Ok(ComputationColumns { value })
    }
}

/* === Public Functions === */

pub fn template() -> Template {
    let duration = Number {
        unit: "s".into(),
        default: Some(0.25),
        min: Some(0.001),
        max: Some(100.0),
        ..Number::new("duration_s", "Capture Duration")
    };
    let iterations = Count {
        default: Some(4096),
        min: Some(1.0),
        max: Some(65536.0),
        ..Count::new("iterations", "Iterations per Sample")
    };
    Template {
        id: "observers".into(),
        label: "Heavy Observers".into(),
        description: "Capture a deterministic compute-heavy observer workload to measure sampling under load.".into(),
        tags: vec!["bench".into(), "observers".into()],
        parameters: [Parameter::from(duration), iterations.into()].into_iter().collect(),
        records: charger::catalog(),
        streams: vec![TemplateStream::window_observer::<ComputationObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![Step {
            id: "capture".into(),
            ..Step::new("Capture Observer Output", capture)
        }],
        criteria: vec![Criterion {
            id: "captured".into(),
            ..Criterion::new("Observer Output Captured", captured)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(
            Document {
                id: format!("{TEMPLATE}.report"),
                ..Document::new("Heavy Observers")
            }
            .into(),
        ),
        ..Template::of::<()>()
    }
}
async fn initialize(ctx: &Context) -> Result<()> {
    ctx.set(Iterations(ctx.parameter("iterations")?));
    suites::open(ctx, Supply::default(), None).await
}
async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let samples = bench.samples_for(ctx.parameter("duration_s")?)?;
    suites::wait(ctx, &bench, samples).await
}
async fn captured(ctx: &Context) -> Result<bool> {
    Ok(ctx.statistics("samples", "value").read().await?.is_some_and(|statistics| statistics.count > 0))
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
