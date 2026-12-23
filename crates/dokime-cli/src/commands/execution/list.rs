/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Read or Update the Host Through the SDK

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroU32;

// Third Party Imports

// Local Imports
use dokime::PageRequest;
use dokime_client_internal::ExecutionsListOptions;
use dokime_presentation::cycle;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, help = "Executions per Host Page")]
    page_size: Option<NonZeroU32>,

    #[arg(long, help = "List Only This Cycle's Executions")]
    cycle: Option<String>,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    let client = settings.sdk(endpoint).await?;
    let parent = args.cycle.unwrap_or_default();
    let mut options = ExecutionsListOptions {
        context: settings.context()?,
        page: Some(PageRequest {
            page_size: args.page_size.map(NonZeroU32::get).unwrap_or_else(|| u32::try_from(settings.page_items.get()).unwrap_or(u32::MAX)),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut rows = Vec::new();
    loop {
        let at = options.at.clone();
        let mut page_request = options.page.clone().unwrap_or_default();
        let page = client.executions.list_with(&parent, Default::default(), Default::default(), Default::default(), options).await?;
        if at.is_some() && page.resolved_at != at {
            return Err("List Executions: Retained Cut Changed During Continuation".into());
        }
        if args.json {
            crate::output::print(&page, true)?;
        }
        rows.extend(page.executions.iter().map(|detail| {
            let summary = detail.summary.clone().unwrap_or_default();
            [
                summary.execution_id,
                detail.admitted_template.as_ref().map(|template| template.label.clone()).unwrap_or_default(),
                cycle::execution_status(detail).to_string(),
                crate::output::time(detail.started_at.as_ref()),
                crate::output::time(detail.finished_at.as_ref()),
                summary.operator,
            ]
        }));
        if page.next_page_token.is_empty() {
            break;
        }
        page_request.page_token = page.next_page_token;
        options = ExecutionsListOptions {
            context: settings.context()?,
            at: page.resolved_at,
            page: Some(page_request),
        };
    }
    if !args.json {
        crate::output::table(["Execution", "Test", "Status", "Started", "Finished", "Operator"], &rows)?;
    }
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
