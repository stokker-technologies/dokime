/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycle List Command

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::num::NonZeroU32;

// Third Party Imports

// Local Imports
use dokime::PageRequest;
use dokime_client_internal::{CycleOrder, CycleOrderKey, CyclesListOptions};
use dokime_presentation::cycle;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, help = "Cycles per Host Page")]
    page_size: Option<NonZeroU32>,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Lists the Newest Cycles First, as the Desktop Does.
pub(crate) async fn run(args: Args, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    let client = settings.sdk(endpoint).await?;
    let page_size = args.page_size.map_or_else(|| u32::try_from(settings.page_items.get()).unwrap_or(u32::MAX), NonZeroU32::get);
    let order = CycleOrder {
        key: CycleOrderKey::CreatedAt as i32,
        descending: true,
    };
    let (mut at, mut page_token, mut rows) = (None, String::new(), Vec::new());
    loop {
        let options = CyclesListOptions {
            context: settings.context()?,
            at: at.clone(),
            page: Some(PageRequest {
                page_size,
                page_token,
                ..Default::default()
            }),
        };
        let page = client.cycles.list_with(Default::default(), Default::default(), order, options).await?;
        if args.json {
            crate::output::print(&page, true)?;
        }
        rows.extend(page.cycles.iter().map(|summary| {
            let result = summary.result.as_ref().map_or_else(|| "-".into(), |result| cycle::result_status(result.status()).to_string());
            [
                summary.cycle_id.clone(),
                summary.metadata.as_ref().map(|metadata| metadata.label.clone()).unwrap_or_default(),
                cycle::cycle_label(summary, false).into(),
                result,
                summary.case_count.to_string(),
                crate::output::time(summary.created_at.as_ref()),
            ]
        }));
        if page.next_page_token.is_empty() {
            break;
        }
        (at, page_token) = (page.resolved_at, page.next_page_token);
    }
    if !args.json {
        crate::output::table(["Cycle", "Label", "Status", "Result", "Cases", "Created"], &rows)?;
    }
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
