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
use dokime::parameters::Number;
use dokime::plugin::{Criterion, Handler, Prompt, Record, Sampling, Step, Template, TemplateStream, Window, WindowObserver};
use dokime::templates::Context;
use dokime::{Aggregate, Error, PromptAction, PromptArchetype, Result, Value, value};

/* === Constants === */

pub const TEMPLATE: &str = "obc.benchmark.exact_values";
pub const METER: &str = "obc.meter";
pub const CONFIRMATION: &str = "obc.benchmark.exact_values.confirmation_record";
pub const CONFIRM: &str = "obc.benchmark.exact_values.confirm";
pub const REGISTER: u64 = 1_152_921_504_606_847_975;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Exact Integer the Revenue Meter Reports Every Sample.
#[derive(dokime::Row)]
#[dokime(package = "obc")]
pub struct MeterRegister {
    pub energy_register: u64,
}

/// One Window of Meter Register Readings.
#[derive(dokime::Message)]
#[dokime(package = "obc")]
pub struct MeterRegisterColumns {
    pub energy_register: Vec<u64>,
}

#[derive(dokime::Record)]
#[dokime(package = "obc")]
pub struct Confirmation {
    pub accepted: bool,
}

/// Reports the Exact Register Each Sample and Advances the Bench by Each Captured Window.
#[derive(Default)]
pub struct MeterObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for MeterObserver {
    type Row = MeterRegister;
    const IDENTIFIER: Option<&'static str> = Some("meter");
    const LABEL: Option<&'static str> = Some("Revenue Meter Register");
    const INTERVAL_SETTING: &'static str = settings::SAMPLE_INTERVAL;
}

impl WindowObserver for MeterObserver {
    type Columns = MeterRegisterColumns;

    async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<MeterRegisterColumns> {
        if suites::captures(ctx) {
            ctx.get::<Bench>()?.advance_by(window.count);
        }
        let samples = usize::try_from(window.count).map_err(|_| Error::Invalid("Read Register: Shorten the Window".into()))?;
        Ok(MeterRegisterColumns { energy_register: vec![REGISTER; samples] })
    }
}

/* === Public Functions === */

pub fn contracts() -> Record<Confirmation> {
    Record::new("confirmation_record", "Meter Readings Confirmed")
}
pub fn prompt() -> Prompt {
    Prompt {
        archetype: PromptArchetype::Confirmation,
        actions: vec![PromptAction::new("yes", "Yes"), PromptAction::new("no", "No")],
        ..Prompt::new("confirm", "Confirm Meter Readings", "Does the Meter Register Look Plausible?")
    }
}
pub fn template() -> Template {
    let duration = Number {
        unit: "s".into(),
        default: Some(0.25),
        min: Some(0.001),
        max: Some(100.0),
        ..Number::new("duration_s", "Capture Duration")
    };
    Template {
        id: "exact_values".into(),
        label: "Exact Values".into(),
        description: "Capture an unsigned meter register and check its statistics come back exact.".into(),
        tags: vec!["bench".into(), "statistics".into()],
        parameters: [duration].into_iter().collect(),
        records: charger::catalog().into_iter().chain([contracts().into()]).collect(),
        prompts: vec![prompt()],
        streams: vec![TemplateStream::window_observer::<MeterObserver>()],
        initialize: Some(Handler::new(initialize)),
        steps: vec![
            Step {
                id: "capture".into(),
                ..Step::new("Capture Meter Register", capture)
            },
            Step {
                id: "confirmation".into(),
                ..Step::new("Confirm Meter Register", confirmation)
            },
        ],
        criteria: vec![Criterion {
            id: "exact_register".into(),
            ..Criterion::new("Exact Meter Register", exact)
        }],
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(document().into()),
        ..Template::of::<()>()
    }
}
pub fn document() -> Document {
    let register = || MeterObserver::field("energy_register");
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
        value: Some(if kind == Aggregate::Percentile { register().percentile(rank) } else { register().aggregate(kind) }),
        ..Default::default()
    });
    let summary = Summary {
        label: "Exact Statistics".into(),
        tiles: tiles.into(),
        ..Default::default()
    };
    let records = Records {
        id: "obc.benchmark.exact_values.records".into(),
        ..Default::default()
    };
    let metering = Section {
        id: "obc.benchmark.exact_values.metering".into(),
        cards: vec![summary.into(), records.into()],
        ..Section::new("Metering")
    };
    Document {
        id: format!("{TEMPLATE}.report"),
        sections: vec![metering],
        ..Document::new("Exact Values")
    }
}
async fn initialize(ctx: &Context) -> Result<()> {
    suites::open(ctx, Supply::default(), None).await
}
async fn capture(ctx: &Context) -> Result<()> {
    let bench = ctx.get::<Bench>()?;
    let samples = bench.samples_for(ctx.parameter("duration_s")?)?;
    suites::wait(ctx, &bench, samples).await
}
async fn confirmation(ctx: &Context) -> Result<()> {
    let answer = ctx.prompt(prompt(), &[]).await?;
    ctx.record(&contracts(), Confirmation { accepted: answer == "Yes" }).await?;
    Ok(())
}
async fn exact(ctx: &Context) -> Result<bool> {
    let Some(statistics) = ctx.statistics("meter", "energy_register").read().await? else {
        return Ok(false);
    };
    let exact = |value: Option<Value>| matches!(value.and_then(|value| value.kind), Some(value::Kind::UnsignedInteger(REGISTER)));
    let confirmed = charger::last(ctx, &contracts()).await?.is_some_and(|record| record.accepted);
    Ok(statistics.count > 0 && exact(statistics.min) && exact(statistics.max) && confirmed)
}
async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.get::<Bench>()?.stop();
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
