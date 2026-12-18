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

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ConfirmationTestTemplate {
    pub fn confirmation() -> Record<bool> {
        Record::of(Self::confirmation, "Confirmation")
    }
    pub fn template() -> Template {
        Template {
            records: vec![Self::confirmation().into()],
            steps: vec![Step::new("Confirm", Self::confirm)],
            criteria: vec![Criterion::new("Confirmed", Self::confirmed)],
            ..Template::of::<Self>()
        }
    }
    async fn confirm(ctx: &Context) -> Result<()> {
        let answer = ctx.prompt("Continue?", &["Yes", "No"]).await?;
        ctx.record(&Self::confirmation(), answer == "Yes").await?;
        Ok(())
    }
    async fn confirmed(ctx: &Context) -> Result<bool> {
        ctx.records(&Self::confirmation()).step(Self::confirm).last().await
    }
}

/* === Public Functions === */

pub fn plugin() -> Plugin {
    let capture = Suite {
        id: "example.capture".into(),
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
    use super::{CaptureSuite, ConfirmationTestTemplate, ExamplePlugin, plugin};
    use dokime::RecordContracts;
    use dokime::encoding::Message;
    use dokime::prelude::*;
    use dokime::templates::Context;
    use dokime::testing::{Answer, Harness};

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
        fn reading() -> Record<i64> {
            Record::new("read", "Reading")
        }
        async fn read(ctx: &Context) -> Result<()> {
            ctx.record(&reading(), 7).await?;
            let value = ctx.plugin::<State>()?.value;
            ctx.record(&ConfirmationTestTemplate::confirmation(), value).await?;
            Ok(())
        }
        let confirmed = Criterion {
            id: "confirmed".into(),
            ..Criterion::new("Confirmed", async |ctx: &Context| {
                let reading = reading();
                let readings = ctx.records(&reading).step(read);
                let kept = readings.last().await? == 7 && readings.rows().await?.len() == 1;
                Ok(kept && ctx.records(&ConfirmationTestTemplate::confirmation()).last().await?)
            })
        };
        let template = Template {
            records: vec![ConfirmationTestTemplate::confirmation().into()],
            steps: vec![Step::new("Read", read)],
            criteria: vec![confirmed],
            ..Template::of::<ConfirmationTestTemplate>()
        };
        let suite = Suite {
            id: "example.renamed".into(),
            templates: vec![template],
            ..Suite::of::<CaptureSuite>()
        };
        let plugin = Plugin {
            state: dokime::plugin::State::new(State { value: true }),
            records: vec![reading().into()],
            suites: vec![suite],
            ..Plugin::of::<ExamplePlugin>("0.1.0")
        };
        let report = Harness::new(plugin, "example.renamed.confirmation").run().await?;
        assert!(report.passed(), "{report:?}");
        assert_eq!(report.records::<bool>("example.renamed.confirmation.confirmation")?, [true]);
        assert_eq!(report.records::<i64>("example.read")?, [7]);
        Ok(())
    }

    #[test]
    fn duplicate_cross_kind_and_empty_identifiers_are_refused() {
        let capture = |records: Vec<TemplateRecord>, steps: Vec<Step>| Template {
            id: "capture".into(),
            label: "Label".into(),
            records,
            steps,
            ..Template::of::<()>()
        };
        let suite = |templates: Vec<Template>| Suite {
            id: "invalid.capture".into(),
            templates,
            ..Suite::of::<CaptureSuite>()
        };
        let invalid = |suites: Vec<Suite>| Plugin {
            id: "invalid".into(),
            suites,
            ..Plugin::of::<()>("0.1.0")
        };
        for template in [
            capture(vec![Record::<bool>::new("same", "One").into(), Record::<String>::new("same", "Two").into()], vec![]),
            capture(vec![Record::<bool>::new("confirm", "One").into()], vec![Step::new("Confirm", ConfirmationTestTemplate::confirm)]),
            capture(vec![Record::<bool>::new("", "Empty").into()], vec![]),
            Template {
                id: String::new(),
                label: "Empty".into(),
                ..Template::of::<()>()
            },
        ] {
            assert!(invalid(vec![suite(vec![template])]).declarations().is_err());
        }
        let twice = vec![suite(vec![ConfirmationTestTemplate::template()]), suite(vec![ConfirmationTestTemplate::template()])];
        assert!(invalid(twice).declarations().is_err());
    }

    #[tokio::test]
    async fn materialized_instances_keep_declared_handlers_and_qualified_evidence() -> Result<()> {
        async fn read(ctx: &Context) -> Result<()> {
            ctx.record(&ConfirmationTestTemplate::confirmation(), true).await?;
            Ok(())
        }
        async fn accept(ctx: &Context) -> Result<bool> {
            ctx.records(&ConfirmationTestTemplate::confirmation()).last().await
        }
        let template = Template {
            id: "channels".into(),
            label: "Channels".into(),
            records: vec![ConfirmationTestTemplate::confirmation().into()],
            steps: vec![Step::new("Read", read)],
            criteria: vec![Criterion::new("Accept", accept)],
            materialize: Some(std::sync::Arc::new(|mut case, _| {
                if case.steps[0].metadata.as_ref().unwrap().identifier != "read" {
                    return Err(Error::Invalid("Materialize: Supply Local Step Identifiers".into()));
                }
                let mut step = case.steps[0].clone();
                case.steps[0].metadata.as_mut().unwrap().identifier = "read_1".into();
                step.metadata.as_mut().unwrap().identifier = "read_2".into();
                case.steps.push(step);
                let mut criterion = case.criteria[0].clone();
                case.criteria[0].metadata.as_mut().unwrap().identifier = "accept_1".into();
                criterion.metadata.as_mut().unwrap().identifier = "accept_2".into();
                case.criteria.push(criterion);
                Ok(case)
            })),
            ..Template::of::<()>()
        };
        let plugin = Plugin {
            id: "channels".into(),
            suites: vec![Suite {
                id: "channels.capture".into(),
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
        assert_eq!(report.records::<bool>("channels.capture.channels.confirmation")?, [true, true]);
        Ok(())
    }

    #[test]
    fn reused_declarations_and_explicit_identifiers_stay_local() -> Result<()> {
        let record = Record::<bool>::new("exact", "A Different Label");
        for suite in ["names.accuracy", "names.production"] {
            let template = Template {
                id: "voltage".into(),
                label: "Another Label".into(),
                records: vec![record.clone().into()],
                steps: vec![Step {
                    id: "take".into(),
                    ..Step::new("Completely Different Label", ConfirmationTestTemplate::confirm)
                }],
                ..Template::of::<()>()
            };
            let declarations = Plugin {
                id: "names".into(),
                suites: vec![Suite {
                    id: suite.into(),
                    label: "Label".into(),
                    templates: vec![template],
                    ..Suite::of::<()>()
                }],
                ..Plugin::of::<()>("0.1.0")
            }
            .declarations()?;
            let section = declarations.sections.iter().find(|section| section.r#type.ends_with(".RecordContracts")).unwrap();
            let records = RecordContracts::decode(section.payload.as_slice()).unwrap();
            assert_eq!(records.records[0].metadata.as_ref().unwrap().identifier, format!("{suite}.voltage.exact"));
            assert!(declarations.operations.iter().any(|operation| operation.id == format!("{suite}.voltage.take")));
        }
        assert_eq!(record.identifier(), "exact");
        Ok(())
    }

    #[tokio::test]
    async fn unknown_answers_and_empty_record_selections_fail() -> Result<()> {
        let report = Harness {
            answers: vec![Answer::new("example.capture.confirmation.question", "unknown")],
            ..Harness::new(plugin(), "example.capture.confirmation")
        }
        .run()
        .await?;
        assert!(report.failure().is_some());
        assert!(report.records::<bool>("example.capture.confirmation.confirmation")?.is_empty());
        let template = Template {
            label: "Capture".into(),
            records: vec![ConfirmationTestTemplate::confirmation().into()],
            criteria: vec![Criterion::new("Confirmed", ConfirmationTestTemplate::confirmed)],
            ..Template::of::<ConfirmationTestTemplate>()
        };
        let plugin = Plugin {
            id: "empty".into(),
            suites: vec![Suite {
                id: "empty.capture".into(),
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
