/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Submit an Execution Control Through the SDK

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime_client_internal::{ExecutionMode, ExecutionsStartOptions};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, help = "Reuse This Identity When Retrying the Same Mutation")]
    request_id: Option<String>,

    #[arg(long, default_value = "", help = "Operator Name Recorded on the Execution")]
    operator: String,

    #[arg(help = "Execution Identifier")]
    execution: String,

    #[arg(long, help = "Print the Result as JSON")]
    json: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    let client = settings.sdk(endpoint).await?;
    let options = ExecutionsStartOptions {
        context: settings.context()?,
        request_id: Some(settings.request_id(args.request_id)?),
    };
    let value = client.executions.start_with(args.execution, ExecutionMode::Automatic, args.operator, options).await?;
    crate::output::print(&value, args.json)
}

/* === Private Functions === */

/* === Tests === */
