/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Watch Execution Events to Terminal Settlement

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use dokime_client_internal::ExecutionsProgressWatchOptions;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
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
    let mut stream = client
        .executions
        .progress
        .watch_with(
            args.execution,
            ExecutionsProgressWatchOptions {
                context: settings.context()?,
                ..Default::default()
            },
        )
        .await?;
    let mut terminal = false;
    while let Some(frame) = stream.next().await? {
        if terminal {
            return Err("Watch Execution: Progress After Settlement".into());
        }
        terminal = frame.sealed;
        crate::output::print(&frame, args.json)?;
        use std::io::Write;
        std::io::stdout().flush()?;
    }
    if !terminal {
        return Err("Watch Execution: Missing Sealed Progress".into());
    }
    Ok(())
}

/* === Private Functions === */

/* === Tests === */
