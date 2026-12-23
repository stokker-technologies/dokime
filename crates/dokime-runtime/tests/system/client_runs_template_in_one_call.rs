/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Run a Template to Its Sealed Result in One Call

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{collections::HashMap, error::Error, sync::Arc};

// Third Party Imports
use tokio::time;

// Local Imports
use dokime::client::{Answers, ConnectionSettings, PromptAnswer, RunOptions};
use dokime::templates::{Context, Step, Template, TemplateParameters};
use dokime::{Plugin, Record, Suite};
use dokime_runtime::services;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct Load {
    #[dokime(label = "Load", unit = "A", default = 1.0)]
    amperes: f64,
}

#[derive(Debug, PartialEq, dokime::Prompt)]
#[dokime(label = "Charger Inspection")]
struct Inspection {
    #[dokime(label = "Note", default = "")]
    note: String,
    #[dokime(label = "Passed", default = false)]
    passed: bool,
}

#[derive(Debug, PartialEq, dokime::Record)]
#[dokime(package = "charger", label = "Inspected")]
struct Inspected {
    #[dokime(label = "Note")]
    note: String,
    #[dokime(label = "Passed")]
    passed: bool,
    #[dokime(label = "Load", unit = "A")]
    load: f64,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn plugin() -> Plugin {
    let inspect = Step::new("Inspect", async |ctx: &Context| {
        if ctx.ask("Is the Door Closed?", &["Yes", "No"]).await? == "Yes" {
            let seen = ctx.prompt(Inspection { note: "Steady".into(), passed: false }, "Look at the Indicator").await?;
            let load = ctx.parameters::<Load>()?.amperes;
            ctx.record(Inspected {
                note: seen.note,
                passed: seen.passed,
                load,
            })
            .await?;
        }
        Ok(())
    });
    let template = Template {
        identifier: "inspection".into(),
        label: "Inspection".into(),
        parameters: TemplateParameters::of::<Load>(),
        records: vec![Inspected::record().into()],
        steps: vec![Step { identifier: "inspect".into(), ..inspect }],
        ..Template::of::<Load>()
    };
    let suite = Suite {
        identifier: "charger.suite".into(),
        label: "Charger".into(),
        templates: vec![template],
        ..Suite::of::<()>()
    };
    Plugin {
        identifier: "charger".into(),
        suites: vec![suite],
        ..Plugin::of::<()>("1.0.0")
    }
}

fn named<const N: usize>(answers: [(&str, PromptAnswer); N]) -> RunOptions {
    RunOptions {
        answers: Answers::Named(answers.map(|(name, answer)| (name.into(), answer)).into()),
    }
}

/* === Tests === */

#[test]
fn client_runs_template_in_one_call() -> Result<(), Box<dyn Error>> {
    super::support::run(Box::pin(async {
        time::timeout(super::support::SYSTEM_HANG_GUARD, async {
            let root = super::support::tempdir()?;
            let settings = (super::support::settings(), super::support::service_settings());
            let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings.0, settings.1).await?;
            let target = Some(format!("http://{}", server.endpoint()));
            let client = dokime::client::connect_with(ConnectionSettings { target, ..Default::default() }).await?;
            client.plugins().register(plugin()).await?;
            let closed = || PromptAnswer::Choice("Yes".into());

            // Prepared Answers Reach Each Prompt; a Field Left Out Keeps What the Step Prefilled
            let passed = PromptAnswer::Fields(HashMap::from([("passed".into(), true.into())]));
            let answers = named([("Is the Door Closed?", closed()), ("Look at the Indicator", passed)]);
            let run = client.run_with::<Load>(Load { amperes: 5.0 }, answers).await?;
            let inspected = run.records(Inspected::record()).last().await?;
            assert_eq!(
                inspected,
                Inspected {
                    note: "Steady".into(),
                    passed: true,
                    load: 5.0
                }
            );

            // A Function Answers Every Case
            let form = || PromptAnswer::Fields(HashMap::from([("note".into(), "Dark".into())]));
            let answers = Answers::From(Arc::new(move |prompt| if prompt.fields.is_empty() { closed() } else { form() }));
            let runs = client.run_all_with::<Load>([Load { amperes: 1.0 }, Load { amperes: 2.0 }], RunOptions { answers }).await?;
            let mut loads = Vec::new();
            for run in &runs {
                let row = run.records(Inspected::record()).last().await?;
                assert_eq!((row.note.as_str(), row.passed), ("Dark", false));
                loads.push(row.load);
            }
            assert_eq!(loads, [1.0, 2.0]);

            // A Prompt Without an Answer Ends the Run, and an Answer Without a Prompt Is Not Silent
            let missing = client.run_with::<Load>(Load::default(), named([("Is the Door Closed?", closed())])).await;
            assert!(missing.err().is_some_and(|error| error.to_string().contains("Answer Prompt Look at the Indicator")));
            let unasked = named([("Is the Door Closed?", PromptAnswer::Choice("No".into())), ("Look at the Lamp", closed())]);
            let unasked = client.run_with::<Load>(Load::default(), unasked).await;
            assert!(unasked.err().is_some_and(|error| error.to_string().contains("No Prompt Asked Look at the Lamp")));
            client.close().await?;
            server.close().await?;
            Ok(())
        })
        .await?
    }))
}
