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
use crate::plugin;
use crate::plugin::temperature::Temperature;
use dokime::Result;
use dokime::documents::{Document, Records, Section};
use dokime::templates::{Context, Criterion, Step, Template, TemplateStream};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

pub struct ConfirmationTestTemplate;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl ConfirmationTestTemplate {
    pub fn template() -> Template {
        let records = Records::default();
        let section = Section {
            cards: vec![records.into()],
            ..Section::new("Confirmation")
        };
        let report = Document {
            sections: vec![section],
            ..Document::new("Confirmation Report")
        };
        Template {
            execution_document: Some(report.clone().into()),
            cycle_document: Some(report.into()),
            streams: vec![TemplateStream::observer::<Temperature>()],
            steps: vec![Step::new("Confirm", Self::confirm)],
            criteria: vec![Criterion::new("Confirmed", Self::confirmed)],
            ..Template::of::<Self>()
        }
    }
    async fn confirm(ctx: &Context) -> Result<()> {
        let answer = ctx.prompt("Continue?", &["Yes", "No"]).await?;
        ctx.record(&plugin::confirmation(), answer == "Yes").await?;
        Ok(())
    }
    async fn confirmed(ctx: &Context) -> Result<bool> {
        ctx.records(&plugin::confirmation()).step(Self::confirm).last().await
    }
}

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */
