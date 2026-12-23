/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Shared Capture Suite

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime::prelude::*;
use dokime::templates::Context;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct CaptureSuite;
pub struct ExamplePlugin;
pub struct ConfirmationTestTemplate;

#[derive(Clone, Debug, PartialEq, dokime::Record)]
#[dokime(package = "example", label = "Confirmation")]
pub struct Confirmation {
    #[dokime(label = "Accepted")]
    pub accepted: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ConfirmationTestTemplate {
    pub fn template() -> Template {
        Template {
            records: vec![Confirmation::record().into()],
            steps: vec![Step::new("Confirm", Self::confirm)],
            criteria: vec![Criterion::new("Confirmed", Self::confirmed)],
            ..Template::of::<Self>()
        }
    }
    async fn confirm(ctx: &Context) -> Result<()> {
        let answer = ctx.ask("Continue?", &["Yes", "No"]).await?;
        ctx.record(Confirmation { accepted: answer == "Yes" }).await?;
        Ok(())
    }
    async fn confirmed(ctx: &Context) -> Result<bool> {
        Ok(ctx.records(Confirmation::record()).step(Self::confirm).last().await?.accepted)
    }
}

/* === Public Functions === */

pub fn plugin() -> Plugin {
    let capture = Suite {
        identifier: "example.capture".into(),
        templates: vec![ConfirmationTestTemplate::template()],
        ..Suite::of::<CaptureSuite>()
    };
    Plugin {
        suites: vec![capture],
        ..Plugin::of::<ExamplePlugin>("0.1.0")
    }
}

/* === Private Functions === */

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::{CaptureSuite, Confirmation, ConfirmationTestTemplate, ExamplePlugin, plugin};
    use dokime::RecordContracts;
    use dokime::encoding::Message;
    use dokime::prelude::*;
    use dokime::templates::{Case, Context, Materializer};
    use dokime::testing::{Answer, Harness, Reply};

    #[test]
    fn marker_types_describe_the_grouped_capture_contract() -> Result<()> {
        let description = plugin().declarations()?;
        let section = description
            .sections
            .iter()
            .find(|section| section.r#type.ends_with(".Suites"))
            .ok_or_else(|| Error::Invalid("Describe Plugin: Include Its Suites".into()))?;
        let suites = dokime::Suites::decode(section.payload.as_slice()).map_err(|error| Error::Invalid(error.to_string()))?;
        let suite = &suites.suites[0];
        assert_eq!(suite.metadata.as_ref().unwrap().identifier, "example.capture");
        let template = &suite.templates[0];
        assert_eq!(template.metadata.as_ref().unwrap().identifier, "example.capture.confirmation");
        assert_eq!(template.steps[0].operation, "example.capture.confirmation.confirm");
        assert!(description.operations.iter().any(|operation| operation.id == "example.capture.confirmation.confirmed"));
        Ok(())
    }

    #[tokio::test]
    async fn plugin_state_is_shared_and_suite_overrides_bind_before_execution() -> Result<()> {
        struct State {
            value: bool,
        }
        // The Plugin's Record Shares Its Local Name With the Step That Writes It.
        #[derive(Clone, Debug, PartialEq, dokime::Record)]
        #[dokime(package = "example", identifier = "read", label = "Reading")]
        struct Reading {
            #[dokime(label = "Value")]
            value: i64,
        }

        async fn read(ctx: &Context) -> Result<()> {
            ctx.record(Reading { value: 7 }).await?;
            let value = ctx.plugin::<State>()?.value;
            ctx.record(Confirmation { accepted: value }).await?;
            Ok(())
        }
        let confirmed = Criterion {
            identifier: "confirmed".into(),
            ..Criterion::new("Confirmed", async |ctx: &Context| {
                let readings = ctx.records(Reading::record()).step(read);
                let kept = readings.last().await?.value == 7 && readings.read().await?.len() == 1;
                Ok(kept && ctx.records(Confirmation::record()).last().await?.accepted)
            })
        };
        let template = Template {
            records: vec![Confirmation::record().into(), Reading::record().into()],
            steps: vec![Step::new("Read", read)],
            criteria: vec![confirmed],
            ..Template::of::<ConfirmationTestTemplate>()
        };
        let suite = Suite {
            identifier: "example.renamed".into(),
            templates: vec![template],
            ..Suite::of::<CaptureSuite>()
        };
        let plugin = Plugin {
            state: dokime::plugin::State::new(State { value: true }),
            suites: vec![suite],
            ..Plugin::of::<ExamplePlugin>("0.1.0")
        };
        let report = Harness::new(plugin, "example.renamed.confirmation").run().await?;
        assert!(report.passed(), "{report:?}");
        assert_eq!(report.records::<Confirmation>("example.confirmation")?, [Confirmation { accepted: true }]);
        assert_eq!(report.records(Reading::record())?, [Reading { value: 7 }]);
        Ok(())
    }

    #[test]
    fn duplicate_and_empty_identifiers_are_refused() {
        #[derive(dokime::Record)]
        #[dokime(package = "example")]
        struct Trip {
            #[dokime(label = "Reason")]
            reason: String,
        }

        let capture = |records: Vec<RecordType>, steps: Vec<Step>| Template {
            identifier: "capture".into(),
            label: "Label".into(),
            records,
            steps,
            ..Template::of::<()>()
        };
        let suite = |templates: Vec<Template>| Suite {
            identifier: "invalid.capture".into(),
            templates,
            ..Suite::of::<CaptureSuite>()
        };
        let invalid = |suites: Vec<Suite>| Plugin {
            identifier: "invalid".into(),
            suites,
            ..Plugin::of::<()>("0.1.0")
        };
        for template in [
            capture(vec![Confirmation::named("One", "same").into(), Confirmation::named("Two", "same").into()], vec![]),
            capture(vec![Confirmation::named("Empty", "").into()], vec![]),
            Template {
                identifier: String::new(),
                label: "Empty".into(),
                ..Template::of::<()>()
            },
        ] {
            assert!(invalid(vec![suite(vec![template])]).declarations().is_err());
        }
        // One Type Listed Twice Is One Record; Two Types Never Share a Name.
        let shared = || vec![Confirmation::record().into()];
        let listed = |name: &str, records| Template {
            identifier: name.into(),
            ..capture(records, vec![])
        };
        assert!(invalid(vec![suite(vec![listed("one", shared()), listed("two", shared())])]).declarations().is_ok());
        let taken = vec![Trip::named("Trip", "confirmation").into()];
        let error = invalid(vec![suite(vec![listed("one", shared()), listed("two", taken)])]).declarations().unwrap_err().to_string();
        assert!(error.contains("Trip") && error.contains("Confirmation") && error.contains("invalid.confirmation"), "{error}");
        let twice = vec![suite(vec![ConfirmationTestTemplate::template()]), suite(vec![ConfirmationTestTemplate::template()])];
        assert!(invalid(twice).declarations().is_err());
    }

    #[tokio::test]
    async fn materialized_instances_keep_declared_handlers_and_qualified_evidence() -> Result<()> {
        async fn read(ctx: &Context, accepted: bool) -> Result<()> {
            ctx.record(Confirmation { accepted }).await?;
            Ok(())
        }
        async fn accept(ctx: &Context, (step, accepted): (&'static str, bool)) -> Result<bool> {
            let shared = ctx.records(Confirmation::record()).step(read).last().await.unwrap_err().to_string();
            assert!(shared.ends_with("Select Step read: Several Steps Run It, So Name One by Its Identifier: read_1, read_2"), "{shared}");
            let unknown = ctx.records(Confirmation::record()).step("read_3").last().await.unwrap_err().to_string();
            assert!(unknown.ends_with("Select Step read_3: Name a Step This Case Runs: read_1, read_2"), "{unknown}");
            Ok(ctx.records(Confirmation::record()).step(step).last().await?.accepted == accepted)
        }
        let template = Template {
            identifier: "channels".into(),
            label: "Channels".into(),
            records: vec![Confirmation::record().into()],
            steps: vec![Step::with_arguments("Read", read, true)],
            criteria: vec![Criterion::with_arguments("Accept", accept, ("read", true))],
            materialize: Some(Materializer::new(|_: ()| {
                let steps = [("read_1", true), ("read_2", false)].map(|(identifier, accepted)| Step {
                    identifier: identifier.into(),
                    ..Step::with_arguments("Read", read, accepted)
                });
                let criteria = [("accept_1", ("read_1", true)), ("accept_2", ("read_2", false))].map(|(identifier, expected)| Criterion {
                    identifier: identifier.into(),
                    ..Criterion::with_arguments("Accept", accept, expected)
                });
                Ok(Case {
                    steps: Some(steps.into()),
                    criteria: Some(criteria.into()),
                    ..Case::default()
                })
            })),
            ..Template::of::<()>()
        };
        let plugin = Plugin {
            identifier: "channels".into(),
            suites: vec![Suite {
                identifier: "channels.capture".into(),
                templates: vec![template],
                ..Suite::of::<CaptureSuite>()
            }],
            ..Plugin::of::<()>("0.1.0")
        };
        let report = Harness::new(plugin, "channels.capture.channels").run().await?;
        assert!(report.passed(), "{report:?}");
        assert_eq!(
            report.criteria().iter().map(|criterion| criterion.criterion.as_str()).collect::<Vec<_>>(),
            ["channels.capture.channels.accept_1", "channels.capture.channels.accept_2"]
        );
        assert_eq!(
            report.records::<Confirmation>("channels.confirmation")?.iter().map(|record| record.accepted).collect::<Vec<_>>(),
            [true, false]
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_case_refuses_steps_its_template_cannot_run() -> Result<()> {
        async fn read(_: &Context) -> Result<()> {
            Ok(())
        }
        async fn write(_: &Context) -> Result<()> {
            Ok(())
        }
        let named = |identifier: &str| Step {
            identifier: identifier.into(),
            ..Step::new("Read", read)
        };
        let repeated = Step { repeatable: true, ..named("read") };
        for (steps, refusal) in [
            (vec![Step::new("Write", write)], "Materialize Step Write: Pass a Function the Template Declares as a Step"),
            (vec![named("one"), named("one")], "Materialize Step Read: Give It an identifier No Other Step of the Case Has, Not \"one\""),
            (vec![repeated], "Materialize Step Read: State How It Runs on the Template's Step, Not on the Case's"),
        ] {
            let template = Template {
                identifier: "refused".into(),
                steps: vec![Step::new("Read", read)],
                materialize: Some(Materializer::new(move |_: ()| {
                    Ok(Case {
                        steps: Some(steps.clone()),
                        ..Case::default()
                    })
                })),
                ..Template::of::<()>()
            };
            let plugin = Plugin {
                identifier: "channels".into(),
                suites: vec![Suite {
                    identifier: "channels.capture".into(),
                    templates: vec![template],
                    ..Suite::of::<CaptureSuite>()
                }],
                ..Plugin::of::<()>("0.1.0")
            };
            let error = Harness::new(plugin, "channels.capture.refused").run().await.unwrap_err().to_string();
            assert!(error.ends_with(refusal), "{error}");
        }
        Ok(())
    }

    #[test]
    fn reused_declarations_and_explicit_identifiers_stay_local() -> Result<()> {
        let record = Confirmation::named("A Different Label", "exact");
        for suite in ["names.accuracy", "names.production"] {
            let template = Template {
                identifier: "voltage".into(),
                label: "Another Label".into(),
                records: vec![record.clone().into()],
                steps: vec![Step {
                    identifier: "take".into(),
                    ..Step::new("Completely Different Label", ConfirmationTestTemplate::confirm)
                }],
                ..Template::of::<()>()
            };
            let declarations = Plugin {
                identifier: "names".into(),
                suites: vec![Suite {
                    identifier: suite.into(),
                    label: "Label".into(),
                    templates: vec![template],
                    ..Suite::of::<()>()
                }],
                ..Plugin::of::<()>("0.1.0")
            }
            .declarations()?;
            let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".RecordContracts")).unwrap();
            let records = RecordContracts::decode(section.payload.as_slice()).unwrap();
            assert_eq!(records.records[0].metadata.as_ref().unwrap().identifier, "names.exact");
            assert!(declarations.operations.iter().any(|operation| operation.id == format!("{suite}.voltage.take")));
        }
        assert_eq!(record.identifier(), "exact");
        Ok(())
    }

    #[tokio::test]
    async fn unknown_answers_and_empty_record_selections_fail() -> Result<()> {
        let report = Harness {
            answers: vec![Answer { prompt: "example.capture.confirmation.question".into(), reply: Reply::Choose("unknown".into()) }],
            ..Harness::new(plugin(), "example.capture.confirmation")
        }
        .run()
        .await?;
        assert!(report.failure().is_some());
        assert!(report.records::<Confirmation>("example.confirmation")?.is_empty());
        let template = Template {
            label: "Capture".into(),
            records: vec![Confirmation::record().into()],
            criteria: vec![Criterion::new("Confirmed", ConfirmationTestTemplate::confirmed)],
            ..Template::of::<ConfirmationTestTemplate>()
        };
        let plugin = Plugin {
            identifier: "empty".into(),
            suites: vec![Suite {
                identifier: "empty.capture".into(),
                templates: vec![template],
                ..Suite::of::<CaptureSuite>()
            }],
            ..Plugin::of::<()>("0.1.0")
        };
        let report = Harness::new(plugin, "empty.capture.confirmation").run().await?;
        assert!(report.failure().is_some());
        assert!(report.criteria().is_empty());
        Ok(())
    }
}
