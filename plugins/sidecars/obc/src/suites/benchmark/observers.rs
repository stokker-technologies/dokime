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
use dokime::plugin::{Criterion, Sampling, Step, Template, Window, WindowObserver};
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
    charger::catalog(
        Template::of::<()>()
            .identifier("observers")
            .label("Heavy Observers")
            .parameter(Parameter::number("duration_s", "Capture Duration").unit("s").default(0.25).range(0.001..=100.0))
            .parameter(Parameter::count("iterations", "Iterations per Sample").default(4096_u64).range(1.0..=65536.0))
            .initialize(initialize)
            .step(Step::new("Capture Observer Output", capture).identifier("capture"))
            .criterion(Criterion::new("Observer Output Captured", captured).identifier("captured"))
            .cleanup(cleanup)
            .uses_observer::<ComputationObserver>()
            .document(Document {
                id: format!("{TEMPLATE}.report"),
                ..Document::new("Heavy Observers")
            }),
    )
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
    Ok(ctx.statistics("samples", "value", "").await?.is_some_and(|statistics| statistics.count > 0))
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
