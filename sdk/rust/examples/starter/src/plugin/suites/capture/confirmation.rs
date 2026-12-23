/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Operator Confirmation

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::plugin::temperature::{Temperature, TemperatureObserver};
use dokime::documents::{Document, Records, Section, TimeSeries};
use dokime::plugin::{Criterion, ObserverType, Step, Template};
use dokime::templates::Context;
use dokime::{Record, Result};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/// The Operator's Answer.
#[derive(dokime::Record)]
#[dokime(package = "starter_project")]
pub struct Confirmation {
    #[dokime(label = "Accepted")]
    pub accepted: bool,
}

pub struct ConfirmationTestTemplate;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ConfirmationTestTemplate {
    pub fn template() -> Template {
        let temperature = TimeSeries {
            y: vec![Temperature::celsius().into()],
            ..Default::default()
        };
        let records = Records::default();
        let section = Section {
            cards: vec![temperature.into(), records.into()],
            ..Section::new("Confirmation")
        };
        let report = Document {
            sections: vec![section],
            ..Document::new("Confirmation Report")
        };
        Template {
            execution_document: Some(report.clone().into()),
            cycle_document: Some(report.into()),
            records: vec![Confirmation::record().into()],
            observers: vec![ObserverType::of::<TemperatureObserver>()],
            steps: vec![Step::new("Confirm", Self::confirm)],
            criteria: vec![Criterion::new("Confirmed", Self::confirmed)],
            ..Template::of::<Self>()
        }
    }
    async fn confirm(ctx: &Context) -> Result<()> {
        let answer = ctx.prompt("Continue?", &["Yes", "No"]).await?;
        ctx.record(Confirmation { accepted: answer == "Yes" }).await?;
        Ok(())
    }
    async fn confirmed(ctx: &Context) -> Result<bool> {
        Ok(ctx.records(Confirmation::record()).step(Self::confirm).last().await?.accepted)
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
