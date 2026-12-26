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
use dokime::templates::{Check, Context, SampleTimes};
use dokime::testing::{Answer, CaseParameters, Evaluated, Harness, Logged, Prompted, Reply};
use dokime::{ExecutionProgressValue, Severity, Termination};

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

#[derive(Clone, Debug, PartialEq, dokime::Stream)]
#[dokime(package = "oven")]
struct Waveform {
    #[dokime(label = "Voltage", unit = "V")]
    voltage: f64,
    #[dokime(label = "Clipped")]
    clipped: Option<bool>,
}

#[derive(dokime::Record)]
#[dokime(package = "oven")]
struct Soaked {
    #[dokime(label = "Temperature", unit = "°C")]
    celsius: f64,
    #[dokime(label = "Door Confirmed")]
    confirmed: bool,
}

/// What the operator finds at the oven door.
#[derive(Debug, PartialEq, dokime::Prompt)]
#[dokime(label = "Door Check", description = "Look at the oven door.")]
struct Door {
    #[dokime(label = "Door Closed", default = false)]
    closed: bool,
    #[dokime(label = "Gap", unit = "mm", min = 0, max = 5, required)]
    gap: Option<f64>,
    #[dokime(label = "Remark")]
    remark: Option<String>,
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
    let soak = Template {
        identifier: "soak".into(),
        label: "Soak".into(),
        records: vec![Soaked::record().into()],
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
    let door = ctx.prompt(Door { closed: true, gap: Some(0.5), remark: None }, "Close the door, then look at it.").await?;
    let hold_s = ctx.parameters::<Setpoint>()?.hold_s;
    if hold_s == 0 {
        return Err(Error::Invalid("Soak: Hold for at Least One Second".into()));
    }
    ctx.sleep(Duration::from_secs(hold_s.into())).await?;
    ctx.progress(1, 1, "Soaked").await?;
    let soaked = Soaked {
        celsius: ctx.get::<Oven>()?.celsius,
        confirmed: door.closed,
    };
    ctx.record(soaked).await?;
    Ok(())
}

async fn held(ctx: &Context) -> Result<Vec<Check>> {
    let statistics = ctx.statistics(Temperature::celsius()).step(soak).read().await?;
    let setpoint = ctx.parameters::<Setpoint>()?.celsius;
    Ok(vec![
        Check { equals: Some(4.into()), ..Check::new("Samples", statistics.count) },
        Check {
            max: Some(setpoint.into()),
            unit: "°C".into(),
            ..Check::new("Mean Temperature", statistics.mean)
        },
    ])
}

/* === Tests === */

#[tokio::test]
async fn author_soaks_an_oven_without_a_host() -> Result<()> {
    // Run the Template In-Process; the Form Is Submitted as It Opened.
    let report = Harness::new(plugin(), "oven.oven.soak").run().await?;
    assert!(report.passed(), "{report:?}");
    let [Evaluated { criterion, passed: true, checks }] = report.criteria() else { panic!("{report:?}") };
    assert_eq!(criterion, "oven.oven.soak.held");
    assert_eq!(checks.iter().map(|judged| judged.passed).collect::<Vec<_>>(), [true, true]);
    assert_eq!(
        report.prompts(),
        [Prompted {
            step: "oven.oven.soak.soak".into(),
            prompt: "oven.oven.soak.door".into(),
            choice: String::new(),
            cancelled: false,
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
        answers: vec![Answer {
            prompt: "oven.oven.soak.door".into(),
            reply: Reply::Cancel,
        }],
        ..Harness::new(plugin(), "oven.oven.soak")
    }
    .run()
    .await?;
    assert_eq!(report.termination(), Termination::Failed);
    assert!(!report.passed());
    assert!(report.criteria().is_empty());
    assert!(report.prompts()[0].cancelled);
    assert!(report.samples(Temperature::stream())?.is_empty());
    assert_eq!(report.logs()[0].message, format!("{:?}", Some(Termination::Failed)));
    Ok(())
}

#[tokio::test]
async fn a_step_writes_the_waveforms_it_measured() -> Result<()> {
    let start = Timestamp { seconds: 100, nanos: 0 };
    let measure = async move |ctx: &Context| {
        let spaced = SampleTimes {
            interval: Duration::from_secs(1),
            ..Default::default()
        };
        let row = |voltage, clipped| Waveform { voltage, clipped };
        ctx.sample(Waveform::stream(), &[], SampleTimes::default()).await?;
        assert_eq!(ctx.samples(Waveform::stream()).count().await?, 0);
        let empty = ctx.statistics(Waveform::voltage()).read().await.unwrap_err().to_string();
        assert!(empty.contains("waveform.voltage Has No Values"), "{empty}");
        ctx.sample(Waveform::stream(), &[row(1.0, Some(true)), row(2.0, None)], SampleTimes { start: Some(start), ..spaced }).await?;

        // Without a Start, the Next Call Follows Those Samples, Which Lie in the Future of a Clock at Zero.
        ctx.sample(Waveform::stream(), &vec![row(3.0, None); 200_000], spaced).await?;
        let statistics = ctx.statistics(Waveform::voltage()).read().await?;
        assert_eq!((statistics.count, statistics.max, statistics.last), (200_002, 3.0, 3.0));

        // Refuse What a Host Refuses: Rows Without an Interval, an Earlier Start and an Observed Stream.
        let refused = |answer: Result<()>, action: &str| assert!(answer.unwrap_err().to_string().contains(action), "{action}");
        let two = [row(4.0, None), row(5.0, None)];
        refused(ctx.sample(Waveform::stream(), &two, SampleTimes::default()).await, "Give the interval Between Rows");
        let early = SampleTimes { start: Some(start), ..spaced };
        refused(ctx.sample(Waveform::stream(), &two, early).await, "Start at or After Its Last Sample, at 1970-01-03T");
        refused(ctx.sample(Temperature::stream(), &[Temperature { celsius: 1.0 }], spaced).await, "Leave It Without an Observer");
        refused(ctx.sample(Waveform::named("Other", "other"), &two, spaced).await, "List It on the Template");
        Ok(())
    };
    let template = Template {
        identifier: "scope".into(),
        steps: vec![Step {
            identifier: "measure".into(),
            ..Step::new("Measure", measure)
        }],
        observers: vec![ObserverType::of::<OvenTemperature>()],
        streams: vec![Waveform::stream().into()],
        ..Template::of::<()>()
    };
    let plugin = Plugin {
        identifier: "oven".into(),
        suites: vec![Suite {
            identifier: "oven.oven".into(),
            templates: vec![template],
            ..Suite::of::<()>()
        }],
        ..Plugin::of::<()>("1.0.0")
    };
    let report = Harness::new(plugin, "oven.oven.scope").run().await?;
    assert_eq!(report.termination(), Termination::Completed, "{report:?}");
    let samples = report.samples(Waveform::stream())?;
    assert_eq!(samples[0].value, Waveform { voltage: 1.0, clipped: Some(true) });
    assert_eq!(samples[1].value, Waveform { voltage: 2.0, clipped: None });
    assert!((100..).zip(&samples).all(|(second, sample)| sample.at == Timestamp { seconds: second, nanos: 0 }));
    Ok(())
}
