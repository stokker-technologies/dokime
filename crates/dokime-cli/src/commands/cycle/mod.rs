/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Cycle Commands

/* === Modules === */

mod append;
mod create;
mod export;
mod list;
mod report;
mod rerun;
mod seal;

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
    /// List Cycles, Newest First.
    List(list::Args),
    /// Download a Cycle's HTML Report.
    Report(report::Args),

    #[command(about = "Download a Self-Contained Evidence ZIP")]
    Export(export::Args),
    /// Create a Cycle From Registered Cases.
    Create(create::Args),
    /// Append Executions to a Cycle.
    Append(append::Args),
    /// Seal a Cycle and Freeze Its Evidence.
    Seal(seal::Args),
    /// Create a New Cycle That Reruns a Cycle's Cases.
    Rerun(rerun::Args),
}

/* === Traits === */

/* === Implementations === */

impl Command {
    pub(crate) fn action(&self) -> &'static str {
        match self {
            Self::List(_) => "List Cycles",
            Self::Report(_) => "Fetch Cycle Report",
            Self::Export(_) => "Export Cycle Evidence",
            Self::Create(_) => "Start Cycle",
            Self::Append(_) => "Append Executions",
            Self::Seal(_) => "Seal Cycle",
            Self::Rerun(_) => "Rerun Cycle",
        }
    }
}

/* === Public Functions === */

pub(crate) async fn run(command: Command, endpoint: Option<String>, settings: crate::settings::Settings) -> crate::Result<()> {
    match command {
        Command::List(args) => list::run(args, endpoint, settings).await,
        Command::Report(args) => report::run(args, endpoint, settings).await,
        Command::Export(args) => export::run(args, endpoint, settings).await,
        Command::Create(args) => create::run(args, endpoint, settings).await,
        Command::Append(args) => append::run(args, endpoint, settings).await,
        Command::Seal(args) => seal::run(args, endpoint, settings).await,
        Command::Rerun(args) => rerun::run(args, endpoint, settings).await,
    }
}

/* === Private Functions === */

/* === Tests === */
