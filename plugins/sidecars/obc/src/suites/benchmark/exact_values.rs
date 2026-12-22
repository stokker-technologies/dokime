/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Exact Unsigned Meter Register and Statistics

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::device::{Bench, Supply};
use crate::records::charger;
use crate::{settings, suites};
use dokime::documents::{Document, Records, Section, Summary, Tile};
use dokime::operations;
use dokime::plugin::{Criterion, Handler, ObserverType, Prompt, Schedule, Step, Template, TemplateParameters, Window, WindowObserver};
use dokime::templates::Context;
use dokime::{Aggregate, Error, PromptAction, PromptArchetype, Record, Result, Value, value};

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.exact_values";
pub const METER: &str = "obc.meter";
pub const CONFIRMATION: &str = "obc.benchmark.exact_values.confirmation_record";
pub const CONFIRM: &str = "obc.benchmark.exact_values.confirm";
pub const REGISTER: u64 = 1_152_921_504_606_847_975;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct ExactValuesParameters {
    #[dokime(label = "Capture Duration", unit = "s", default = 0.25, min = 0.001, max = 100)]
    duration_s: f64,
}

/// The exact integer the revenue meter reports every sample.
#[derive(Clone, dokime::Stream)]
#[dokime(package = "obc", identifier = "meter", label = "Revenue Meter Register")]
pub struct MeterRegister {
    #[dokime(label = "Energy Register")]
    pub energy_register: u64,
}

#[derive(dokime::Record)]
#[dokime(package = "obc", identifier = "confirmation_record", label = "Meter Readings Confirmed")]
pub struct Confirmation {
    #[dokime(label = "Accepted")]
    pub accepted: bool,
}

/// Reports the Exact Register Each Sample and Advances the Bench by Each Captured Window.
#[derive(Default)]
pub struct MeterObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for MeterObserver {
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl WindowObserver for MeterObserver {
    type Stream = MeterRegister;

    async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<Vec<MeterRegister>> {
        if suites::captures(ctx) {
            ctx.get::<Bench>()?.advance_by(window.count);
        }
        let samples = usize::try_from(window.count).map_err(|_| Error::Invalid("Read Register: Shorten the Window".into()))?;
        Ok(vec![MeterRegister { energy_register: REGISTER }; samples])
    }
}

/* === Public Functions === */

pub fn prompt() -> Prompt {
    Prompt {
        archetype: PromptArchetype::Confirmation,
        actions: vec![PromptAction::new("yes", "Yes"), PromptAction::new("no", "No")],
        ..Prompt::new("confirm", "Confirm Meter Readings", "Does the Meter Register Look Plausible?")
    }
}
pub fn template() -> Template {
    Template {
        identifier: "exact_values".into(),
        label: "Exact Values".into(),
        description: "Capture an unsigned meter register and check its statistics come back exact.".into(),
        tags: vec!["bench".into(), "statistics".into()],
        parameters: TemplateParameters::of::<ExactValuesParameters>(),
        records: charger::catalog().into_iter().chain([Confirmation::record().into()]).collect(),
        prompts: vec![prompt()],
        observers: vec![ObserverType::window::<MeterObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                identifier: "capture".into(),
                ..Step::new("Capture Meter Register", capture)
            },
            Step {
                identifier: "confirmation".into(),
                ..Step::new("Confirm Meter Register", confirmation)
            },
        ],
        criteria: vec![Criterion {
            identifier: "exact_register".into(),
            ..Criterion::new("Exact Meter Register", exact)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(document().into()),
        ..Template::of::<()>()
    }
}
pub fn document() -> Document {
    let statistics = [
        ("Count", Aggregate::Count, 0.0),
        ("Sum", Aggregate::Sum, 0.0),
        ("Mean", Aggregate::Mean, 0.0),
        ("Median", Aggregate::Median, 0.0),
        ("Min", Aggregate::Min, 0.0),
        ("Max", Aggregate::Max, 0.0),
        ("First", Aggregate::First, 0.0),
        ("Last", Aggregate::Last, 0.0),
        ("P05", Aggregate::Percentile, 5.0),
        ("P95", Aggregate::Percentile, 95.0),
        ("P99", Aggregate::Percentile, 99.0),
    ];
    let tiles = statistics.map(|(name, kind, rank)| Tile {
        label: name.into(),
        value: Some(if kind == Aggregate::Percentile {
            MeterRegister::energy_register().percentile(rank)
        } else {
            MeterRegister::energy_register().aggregate(kind)
        }),
        ..Default::default()
    });
    let summary = Summary {
        label: "Exact Statistics".into(),
        tiles: tiles.into(),
        ..Default::default()
    };
    let records = Records {
        identifier: "obc.benchmark.exact_values.records".into(),
        ..Default::default()
    };
    let metering = Section {
        identifier: "obc.benchmark.exact_values.metering".into(),
        cards: vec![summary.into(), records.into()],
        ..Section::new("Metering")
    };
    Document {
        identifier: format!("{TEMPLATE}.report"),
        sections: vec![metering],
        ..Document::new("Exact Values")
    }
}
async fn initialize(ctx: &Context) -> Result<()> {
    suites::open(ctx, Supply::default(), None).await
}
async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let samples = bench.samples_for(ctx.parameters::<ExactValuesParameters>()?.duration_s)?;
    suites::wait(ctx, &bench, samples).await
}
async fn confirmation(ctx: &Context) -> Result<()> {
    let answer = ctx.prompt(prompt(), &[]).await?;
    ctx.record(Confirmation { accepted: answer == "Yes" }).await?;
    Ok(())
}
async fn exact(ctx: &Context) -> Result<bool> {
    let Some(statistics) = ctx.statistics(MeterRegister::energy_register()).read().await? else {
        return Ok(false);
    };
    let exact = |value: Option<Value>| matches!(value.and_then(|value| value.kind), Some(value::Kind::UnsignedInteger(REGISTER)));
    let confirmed = ctx.records(Confirmation::record()).last_or_none().await?.is_some_and(|record| record.accepted);
    Ok(statistics.count > 0 && exact(statistics.min) && exact(statistics.max) && confirmed)
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
