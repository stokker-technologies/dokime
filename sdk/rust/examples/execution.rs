/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Features Shared by Host Stories

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::env;
use std::sync::Mutex;
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime::RetryPolicy;
use dokime::documents::{Document, HeatStrip, Section, TimeSeries, Trace};
use dokime::operations;
use dokime::templates::{Case, Context, Materializer, StatisticsReadOptions};
use dokime::{Classification, prelude::*};
use dokime::{Severity, value::Kind};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

struct ExecutionPlugin;
struct ExecutionSuite;
struct CaptureTestTemplate;

#[derive(dokime::Stream)]
#[dokime(package = "execution")]
struct Reading {
    #[dokime(label = "Value")]
    value: f64,
}

#[derive(dokime::Parameters)]
struct Parameters {
    #[dokime(label = "Value", default = 10.0)]
    value: f64,
    #[dokime(label = "Failing Attempts", default = 0)]
    fail_attempts: u32,
    #[dokime(label = "Evaluate Criteria", default = true)]
    evaluate: bool,
    #[dokime(label = "Fail Initialization")]
    initialize_failure: Option<bool>,
    #[dokime(label = "Ask During Initialization")]
    initialize_question: Option<bool>,
}

#[derive(dokime::Record)]
#[dokime(package = "execution")]
struct Attempt {
    #[dokime(label = "Value")]
    value: f64,
    #[dokime(label = "Attempt")]
    attempt: u32,
}

struct Bench {
    value: f64,
    fail_attempts: u32,
    settled: Mutex<Vec<&'static str>>,
}

/// Reports the Execution's Configured Value on Each Sample.
#[derive(Default)]
struct ReadingObserver;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for ReadingObserver {}

impl Observer for ReadingObserver {
    type Streams = Reading;

    async fn sample(&mut self, ctx: &operations::Context) -> Result<Reading> {
        Ok(Reading { value: ctx.get::<Bench>()?.value })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let reading = TimeSeries {
        y: vec![Trace::from(Reading::value())],
        ..Default::default()
    };
    let label = dokime::DataExpression {
        kind: Some(dokime::data_expression::Kind::Literal(dokime::Value { kind: Some(Kind::Text("Reading".into())) })),
        ..Default::default()
    };
    let latest = HeatStrip {
        label: "Latest Reading".into(),
        y: vec![Trace::from(Reading::value())],
        cells: Some(label),
        ..Default::default()
    };
    let measurements = Section {
        cards: vec![reading.into(), latest.into()],
        ..Section::new("Measurements")
    };
    let document = Document {
        sections: vec![measurements],
        ..Document::new("Execution Report")
    };
    let revision = env::var("DOKIME_EXECUTION_REVISION").unwrap_or_else(|_| "1".into());
    let revised = revision != "1";
    let measure = Step {
        identifier: "measure".into(),
        policy: Some(OperationPolicy {
            retries: Some(RetryPolicy {
                total_attempts: 2,
                initial: Duration::from_millis(100),
                ..Default::default()
            }),
            ..Default::default()
        }),
        replay_safe: true,
        ..Step::new("Measure", measure)
    };
    let template = Template {
        label: "Execution Capture".into(),
        description: revision,
        records: vec![Attempt::record().into()],
        parameters: TemplateParameters::of::<Parameters>(),
        initialize: Some(Handler::new(initialize)),
        steps: vec![Step::with_arguments("Settle", settle, "declared"), measure.clone()],
        criteria: vec![Criterion {
            identifier: "own_measurements".into(),
            ..Criterion::new("Own Measurements", own_measurements)
        }],
        materialize: Some(Materializer::new(move |parameters: Parameters| {
            if parameters.fail_attempts == u32::MAX {
                return Err(Error::Invalid("Materialize: Correct the Failure Count".into()));
            }
            let baseline = Step {
                identifier: "baseline".into(),
                ..Step::with_arguments("Baseline", settle, "before")
            };
            let tail = Step {
                identifier: "tail".into(),
                ..Step::with_arguments("Tail", settle, "after")
            };
            let mut steps = vec![baseline, measure.clone()];
            if !revised {
                steps.push(tail);
            }
            Ok(Case {
                steps: Some(steps),
                criteria: (!parameters.evaluate).then(Vec::new),
                ..Case::default()
            })
        })),
        cleanup: Some(Handler::new(cleanup)),
        execution_document: Some(document.into()),
        observers: vec![ObserverType::of::<ReadingObserver>()],
        ..Template::of::<CaptureTestTemplate>()
    };
    let plugin = Plugin {
        suites: vec![Suite {
            identifier: "execution.execution".into(),
            templates: vec![template],
            ..Suite::of::<ExecutionSuite>()
        }],
        ..Plugin::of::<ExecutionPlugin>("1.0.0")
    };
    plugin.run()
}

async fn initialize(ctx: &Context) -> Result<()> {
    let parameters = ctx.parameters::<Parameters>()?;
    ctx.set(Bench {
        value: parameters.value,
        fail_attempts: parameters.fail_attempts,
        settled: Mutex::default(),
    });
    if parameters.initialize_failure == Some(true) {
        return Err(Error::Invalid("Initialize Execution: Resolve the Fixture's Requested Initialization Failure".into()));
    }
    if parameters.initialize_question == Some(true) {
        ctx.prompt("Continue Initialization?", &["Continue"]).await?;
    }
    // Resolve Host Facts Through the Active Invocation.
    let environment = ctx.environment().await?;
    if environment.backend_pid == 0 || environment.in_step {
        return Err(Error::Invalid("Initialize: Read the Host Environment Outside a Step".into()));
    }
    let _now = ctx.now().await?;

    ctx.log(Severity::Info, parameters.value.to_string()).await
}

async fn settle(ctx: &Context, position: &'static str) -> Result<()> {
    ctx.get::<Bench>()?.settled.lock().unwrap().push(position);
    ctx.sleep(Duration::from_secs(1)).await
}

async fn measure(ctx: &Context) -> Result<()> {
    if ctx.attempt() == 1 {
        ctx.prompt("Continue the Measurement?", &["Continue"]).await?;
    }
    let bench = ctx.get::<Bench>()?;
    ctx.record(Attempt {
        value: bench.value,
        attempt: ctx.attempt(),
    })
    .await?;
    ctx.sleep(Duration::from_secs(1)).await?;
    if ctx.attempt() <= bench.fail_attempts {
        return Err(Error::failure(Classification::Transient, "measurement_failed", "Measurement Failed", "Retry the Measurement"));
    }
    Ok(())
}

async fn own_measurements(ctx: &Context) -> Result<bool> {
    let stats = ctx.statistics(Reading::value()).step(measure).snapshot(StatisticsReadOptions::default()).await?;
    let repeated = ctx.statistics(Reading::value()).step(measure).snapshot(StatisticsReadOptions { at: stats.at.clone() }).await?;
    let mut latest = ctx.statistics(Reading::value()).step(measure).snapshot(StatisticsReadOptions::default()).await?;
    let advanced = latest.at.as_ref().zip(stats.at.as_ref()).is_some_and(|(latest, first)| {
        latest.positions.iter().any(|current| {
            first.positions.iter().any(|previous| current.history == previous.history && current.sequence > previous.sequence)
        })
    });
    latest.at = stats.at.clone();
    let attempt = ctx.records(Attempt::record()).step(measure).last_or_none().await?;
    // Two Steps Run One Handler, Each With Its Own Argument, So Only an Identifier Selects One of Them.
    let settled = ctx.get::<Bench>()?.settled.lock().unwrap().clone();
    let twice = settled == ["before", "after"];
    let shared = ctx.records(Attempt::record()).step(settle).count().await;
    let ambiguous = shared.is_err_and(|error| error.to_string().ends_with("Name One by Its Identifier: baseline, tail"));
    let before = ctx.records(Attempt::record()).step("baseline").count().await?;
    if twice != ambiguous || before != 0 {
        return Err(Error::Invalid(format!("Select Steps by Handler and Identifier: {settled:?}, {ambiguous}, {before}")));
    }
    Ok(stats == repeated
        && stats == latest
        && advanced
        && stats.value.as_ref().is_some_and(|statistics| statistics.count > 0)
        && stats.value.as_ref().and_then(|statistics| statistics.min.as_ref()).and_then(|value| value.kind.as_ref())
            == Some(&Kind::Number(ctx.get::<Bench>()?.value))
        && stats.value.as_ref().map(|statistics| &statistics.max) == stats.value.as_ref().map(|statistics| &statistics.min)
        && attempt.is_some_and(|record| record.value == ctx.get::<Bench>().map(|bench| bench.value).unwrap_or_default()))
}

async fn cleanup(ctx: &Context) -> Result<()> {
    ctx.log(Severity::Info, ctx.get::<Bench>()?.value.to_string()).await
}

/* === Tests === */
