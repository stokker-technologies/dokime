/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// An Author Tests a Template Without a Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::time::Duration;

// Third Party Imports
use prost_types::Timestamp;

// Local Imports
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::Context;
use dokime::testing::{Answer, CaseParameters, Evaluated, Harness, Logged, Prompted};
use dokime::{ExecutionProgressValue, PromptAction, Severity, Termination, Value, value::Kind};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct Setpoint {
    #[dokime(label = "Setpoint", unit = "°C", default = 85.0)]
    celsius: f64,
    #[dokime(label = "Hold Time", unit = "s", default = 2)]
    hold_s: u32,
}

#[derive(dokime::Stream)]
#[dokime(package = "oven")]
struct Temperature {
    #[dokime(label = "Temperature", unit = "°C")]
    celsius: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "oven")]
struct Soaked {
    #[dokime(label = "Temperature", unit = "°C")]
    celsius: f64,
    #[dokime(label = "Door Confirmed")]
    confirmed: bool,
}

struct Oven {
    celsius: f64,
}

#[derive(Default)]
struct OvenTemperature;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Schedule for OvenTemperature {
    const INTERVAL: Duration = Duration::from_millis(500);
}

impl Observer for OvenTemperature {
    type Streams = Temperature;

    async fn sample(&mut self, ctx: &operations::Context) -> Result<Temperature> {
        Ok(Temperature { celsius: ctx.get::<Oven>()?.celsius })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn plugin() -> Plugin {
    let door = Prompt {
        actions: vec![PromptAction::new("cancel", "Cancel"), PromptAction::new("closed", "Closed")],
        ..Prompt::new("door", "Door", "Is the Door Closed?")
    };
    let soak = Template {
        identifier: "soak".into(),
        label: "Soak".into(),
        records: vec![Soaked::record().into()],
        prompts: vec![door],
        parameters: TemplateParameters::of::<Setpoint>(),
        initialize: Some(Handler::new(async |ctx: &Context| {
            ctx.set(Oven {
                celsius: ctx.parameters::<Setpoint>()?.celsius,
            });
            Ok(())
        })),
        steps: vec![Step {
            identifier: "soak".into(),
            ..Step::new("Soak", soak)
        }],
        criteria: vec![Criterion {
            identifier: "held".into(),
            ..Criterion::new("Held Setpoint", held)
        }],
        cleanup: Some(Handler::new(async |ctx: &Context| ctx.log(Severity::Info, format!("{:?}", ctx.termination())).await)),
        observers: vec![ObserverType::of::<OvenTemperature>()],
        ..Template::of::<()>()
    };
    Plugin {
        identifier: "oven".into(),
        suites: vec![Suite {
            identifier: "oven.oven".into(),
            label: "Oven".into(),
            templates: vec![soak],
            ..Suite::of::<()>()
        }],
        ..Plugin::of::<()>("1.0.0")
    }
}

async fn soak(ctx: &Context) -> Result<()> {
    let door = ctx.prompt_answer(Prompt::new("door", "Door", "Close the Door"), Default::default()).await?;
    let hold_s = ctx.parameters::<Setpoint>()?.hold_s;
    if hold_s == 0 {
        return Err(Error::Invalid("Soak: Hold for at Least One Second".into()));
    }
    ctx.sleep(Duration::from_secs(hold_s.into())).await?;
    ctx.progress(1, 1, "Soaked").await?;
    let soaked = Soaked {
        celsius: ctx.get::<Oven>()?.celsius,
        confirmed: door.action == "closed",
    };
    ctx.record(soaked).await?;
    Ok(())
}

async fn held(ctx: &Context) -> Result<bool> {
    let statistics = ctx.statistics(Temperature::celsius()).step(soak).read().await?.unwrap_or_default();
    Ok(statistics.count == 4
        && statistics.mean
            == Some(Value {
                kind: Some(Kind::Number(ctx.parameters::<Setpoint>()?.celsius)),
            }))
}

/* === Tests === */

#[tokio::test]
async fn author_soaks_an_oven_without_a_host() -> Result<()> {
    // Run the Template In-Process; the Declared Prompt Takes Its First Non-Cancel Action.
    let report = Harness::new(plugin(), "oven.oven.soak").run().await?;
    assert!(report.passed(), "{report:?}");
    assert_eq!(
        report.criteria(),
        [Evaluated {
            criterion: "oven.oven.soak.held".into(),
            passed: true
        }]
    );
    assert_eq!(
        report.prompts(),
        [Prompted {
            step: "oven.oven.soak.soak".into(),
            prompt_type: "oven.oven.soak.door".into(),
            action: "closed".into(),
        }]
    );

    // The Sleep Grants One Window of Every Sample Due by Its End, Inside the Step.
    let samples = report.samples(Temperature::stream())?;
    let times = samples.iter().map(|sample| (sample.at.seconds, sample.at.nanos)).collect::<Vec<_>>();
    assert_eq!(times, [(0, 500_000_000), (1, 0), (1, 500_000_000), (2, 0)]);
    assert!(samples.iter().all(|sample| sample.step == "oven.oven.soak.soak" && sample.value.celsius == 85.0));
    assert_eq!(report.now(), Timestamp { seconds: 2, nanos: 0 });

    // Records, Progress and Cleanup Logs Are Inspected as Typed Values.
    let soaked = report.records(Soaked::record())?;
    assert_eq!(soaked.len(), 1);
    assert_eq!((soaked[0].celsius, soaked[0].confirmed), (85.0, true));
    assert!(matches!(report.progress(), Some(ExecutionProgressValue { completed: 1, total: 1, .. })));
    assert_eq!(
        report.logs(),
        [Logged {
            step: String::new(),
            severity: Severity::Info,
            message: format!("{:?}", Some(Termination::Completed)),
        }]
    );

    // Answer the Prompt Programmatically and Change the Parameters for a Failing Run.
    let report = Harness {
        parameters: CaseParameters::of(Setpoint { celsius: 40.0, hold_s: 0 }),
        answers: vec![Answer::new("oven.oven.soak.door", "cancel")],
        ..Harness::new(plugin(), "oven.oven.soak")
    }
    .run()
    .await?;
    assert_eq!(report.termination(), Termination::Failed);
    assert!(!report.passed());
    assert!(report.criteria().is_empty());
    assert_eq!(report.prompts()[0].action, "cancel");
    assert!(report.samples(Temperature::stream())?.is_empty());
    assert_eq!(report.logs()[0].message, format!("{:?}", Some(Termination::Failed)));
    Ok(())
}
