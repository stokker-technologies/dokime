/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Commands

/* === Modules === */

mod export;
mod list;
mod prompt;
mod report;
mod show;
mod start;
mod stop;
mod wait;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Show an Execution.
    Show(show::Args),
    /// List Executions.
    List(list::Args),
    /// Start an Execution.
    Start(start::Args),
    /// Stop a Running Execution.
    Stop(stop::Args),

    /// Follow an Execution's Progress Until It Ends.
    Wait(wait::Args),

    /// Download an Execution's HTML Report.
    Report(report::Args),

    #[command(about = "Download a Self-Contained Evidence ZIP")]
    Export(export::Args),

    /// Read and Answer Operator Prompts.
    #[command(subcommand)]
    Prompt(prompt::Command),
}

/* === Traits === */

/* === Implementations === */

impl Command {
    pub(crate) fn action(&self) -> &'static str {
        match self {
            Self::List(_) => "List Executions",
            Self::Show(_) => "Read Execution",
            Self::Start(_) => "Start Execution",
            Self::Stop(_) => "Stop Execution",
            Self::Wait(_) => "Watch Execution",
            Self::Report(_) => "Fetch Report",
            Self::Export(_) => "Export Execution Evidence",
            Self::Prompt(command) => command.action(),
        }
    }
}

/* === Public Functions === */

pub(crate) async fn run(command: Command, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    match command {
        Command::Show(args) => show::run(args, endpoint, settings).await,
        Command::List(args) => list::run(args, endpoint, settings).await,
        Command::Start(args) => start::run(args, endpoint, settings).await,
        Command::Stop(args) => stop::run(args, endpoint, settings).await,
        Command::Wait(args) => wait::run(args, endpoint, settings).await,
        Command::Report(args) => report::run(args, endpoint, settings).await,
        Command::Export(args) => export::run(args, endpoint, settings).await,
        Command::Prompt(args) => prompt::run(args, endpoint, settings).await,
    }
}

/* === Private Functions === */

/* === Tests === */
