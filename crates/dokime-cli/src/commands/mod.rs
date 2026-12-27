/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Command Dispatch

/* === Modules === */

mod catalog;
mod completions;
mod cycle;
mod doctor;
mod download;
mod execution;
mod id_file;
mod installer;
mod operation;
pub(crate) mod pairing;
mod plan;
mod plugin;
mod proto;
mod server;
mod status;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports

// Third Party Imports

// Local Imports
use crate::{Result, settings::Settings};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Run a Dokime Host.
    Server(server::Args),

    /// Bundle, Install and Manage Plugins.
    #[command(subcommand)]
    Plugin(plugin::Command),

    /// Export the Dokime Protocol Contracts.
    #[command(subcommand)]
    Proto(proto::Command),

    /// Browse the Suites That Installed Plugins Provide.
    #[command(subcommand)]
    Catalog(catalog::Command),

    /// Select and Materialize Test Cases.
    #[command(subcommand)]
    Plan(plan::Command),

    /// Create, Run and Seal Test Cycles.
    #[command(subcommand)]
    Cycle(cycle::Command),

    /// Run, Watch and Report Executions.
    #[command(subcommand)]
    Execution(execution::Command),

    /// Diagnose Local Host Problems.
    #[command(subcommand)]
    Doctor(doctor::Command),

    /// Grant Operators and Clients Access to a Host.
    #[command(subcommand)]
    Access(pairing::Command),

    /// Show Host Status.
    Status(status::Args),

    /// Discover and Call Host Operations.
    #[command(subcommand)]
    Operation(operation::Command),

    /// Print a Shell Completion Script.
    Completions(completions::Args),

    Installer(installer::Args),
}

/* === Traits === */

/* === Implementations === */

impl Command {
    /// Whether the Command Works Without Connecting to a Host.
    pub fn local(&self) -> bool {
        match self {
            Self::Installer(_) | Self::Completions(_) | Self::Server(_) | Self::Doctor(_) | Self::Proto(_) => true,
            Self::Plugin(command) => command.local(),
            _ => false,
        }
    }

    pub fn action(&self) -> &'static str {
        match self {
            Self::Server(_) => "Start Host",
            Self::Plugin(command) => command.action(),
            Self::Proto(_) => "Export Protocol",
            Self::Catalog(command) => command.action(),
            Self::Plan(command) => command.action(),
            Self::Cycle(command) => command.action(),
            Self::Execution(command) => command.action(),
            Self::Doctor(_) => "Diagnose Storage",
            Self::Access(command) => command.action(),
            Self::Status(_) => "Read Host Status",
            Self::Operation(command) => command.action(),
            Self::Completions(_) => "Print Completions",
            Self::Installer(_) => "Package Installer",
        }
    }
}

/* === Public Functions === */

pub(crate) async fn run(command: Command, endpoint: Option<String>, mut settings: Settings) -> Result<()> {
    if let Command::Plugin(command) = &command {
        command.admit(&dokime_runtime::policy::Policy::enforced())?;
    }
    if !command.local() {
        settings.pairing = settings.remote.as_deref().map(pairing::read).transpose()?;
    }
    match command {
        Command::Installer(args) => installer::run(args).await,
        Command::Completions(args) => completions::run(args),
        Command::Server(args) => Box::pin(server::run(args, endpoint, settings)).await,
        Command::Plugin(command) => plugin::run(command, endpoint, settings).await,
        Command::Proto(command) => proto::run(command),
        Command::Catalog(command) => catalog::run(command, endpoint, settings).await,
        Command::Plan(command) => plan::run(command, endpoint, settings).await,
        Command::Cycle(command) => cycle::run(command, endpoint, settings).await,
        Command::Execution(command) => execution::run(command, endpoint, settings).await,
        Command::Access(command) => pairing::run(command, endpoint, settings).await,
        Command::Doctor(command) => Box::pin(doctor::run(command, settings)).await,
        Command::Status(args) => status::run(args, endpoint, settings).await,
        Command::Operation(command) => operation::run(command, endpoint, settings).await,
    }
}

/* === Private Functions === */

/* === Tests === */
