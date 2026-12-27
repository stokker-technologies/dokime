/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Command-Line Startup

/* === Modules === */

mod cli;
mod commands;
mod environment;
mod error;
mod output;
mod settings;
mod throwaway;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{env, io::ErrorKind::BrokenPipe, path::Path, process::ExitCode, result};

// Third Party Imports
use clap::{CommandFactory, Parser, error::ErrorKind};
use tokio::runtime::Builder;

// Local Imports

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

type Result<T> = result::Result<T, error::Error>;

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

fn main() -> ExitCode {
    let mut cli = cli::Cli::parse();
    if cli.version {
        return match cli::version(cli.json).and_then(output::line) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Read Build Version: {error}");
                ExitCode::from(error.exit_code())
            }
        };
    }
    let command = cli
        .command
        .take()
        .unwrap_or_else(|| cli::Cli::command().error(ErrorKind::MissingSubcommand, "Select a Command or Use --version").exit());
    let runtime = match Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Start Command Runtime: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run(cli, command));
    // A Cancelled Console Read Must Not Keep the Process Alive After Owned Cleanup.
    runtime.shutdown_background();
    result
}

async fn run(mut cli: cli::Cli, command: commands::Command) -> ExitCode {
    if cli.remote.is_none()
        && cli.endpoint.is_none()
        && !command.local()
        && let Some(selected) = env::var_os("DOKIME_REMOTE").filter(|value| !value.is_empty())
    {
        // The SDKs Read the Variable the Same Way: a Pairing File, or Else the Address of a Host.
        if Path::new(&selected).extension().is_some_and(|extension| extension == "pair") {
            cli.remote = Some(selected.into());
        } else if let Some(address) = selected.to_str().filter(|address| address.starts_with("http://")) {
            cli.endpoint = Some(address.to_owned());
        } else {
            eprintln!("Read DOKIME_REMOTE: Name a .pair File or an Address Such as http://127.0.0.1:7000");
            return ExitCode::from(2);
        }
    }
    let mut settings = match settings::Settings::load(cli.config.as_deref(), cli.connect_timeout) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("Read Configuration: {error}");
            return ExitCode::from(2);
        }
    };
    if let Some(namespace) = cli.credential_namespace {
        settings.credential_namespace = Some(namespace);
        if let Err(error) = settings.credentials() {
            eprintln!("Read Configuration: {error}");
            return ExitCode::from(2);
        }
    }
    settings.remote = cli.remote;
    let action = command.action();
    match Box::pin(commands::run(command, cli.endpoint.or(settings.endpoint.clone()), settings)).await {
        Ok(()) => ExitCode::SUCCESS,
        // The Reader Has Enough, as in `dokime execution list | head`.
        Err(error::Error::Output(error)) if error.kind() == BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{action}: {}", harmos_runtime::failure::Report(&error));
            let code = error.exit_code();
            ExitCode::from(code)
        }
    }
}

/* === Tests === */
