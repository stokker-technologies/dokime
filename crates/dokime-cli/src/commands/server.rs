/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Host the Independent Runtime

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

// Third Party Imports
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{EnvFilter, prelude::*};

// Local Imports
use crate::{Result, error::Error, settings::Settings};
use dokime_runtime::services::{self, Server};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, help = "Storage Root; Defaults to the Configured Root")]
    storage: Option<PathBuf>,

    #[arg(long, help = "Use the Controlled Execution Clock for Deterministic Stories")]
    controlled_clock: bool,

    #[arg(long, help = "Read Host Variables From This File; Process Variables Take Precedence")]
    env_file: Option<PathBuf>,

    #[arg(long, help = "Stop Once Standard Input Ends, So the Host Never Outlives the Program That Started It")]
    stop_on_input_end: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, endpoint: Option<String>, settings: Settings) -> Result<()> {
    let storage =
        args.storage.or(settings.storage.clone()).ok_or_else(|| Error::Invalid("Supply --storage PATH or Configure storage".into()))?;
    let server = start(&storage, endpoint, args.controlled_clock, args.env_file.as_deref(), &settings, false).await?;
    crate::output::line(format!("http://{}", server.endpoint()))?;
    io::stdout().flush()?;
    let (mut input, mut ignored) = (tokio::io::stdin(), tokio::io::sink());
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        result = terminated() => result?,
        result = tokio::io::copy(&mut input, &mut ignored), if args.stop_on_input_end => { result?; }
    }
    server.close().await?;
    Ok(())
}

pub(crate) async fn start(
    storage: &Path, endpoint: Option<String>, controlled_clock: bool, env_file: Option<&Path>, settings: &Settings, console: bool,
) -> Result<Server> {
    // Resolve Every Environment Read Before the Host Starts
    let environment = crate::environment::Environment::read(env_file)?;
    let mut filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .parse(environment.get("RUST_LOG").unwrap_or_default())
        .map_err(|error| Error::Invalid(format!("Configure Diagnostic Logging: {error}")))?;
    if console {
        // A Console Shows What Plugins Started From It Write to Standard Error, Such as a Development Plugin's Traceback.
        filter = filter.add_directive("harmos::plugin::stderr=debug".parse().expect("valid plugin output directive"));
    }
    let endpoint = endpoint.ok_or_else(|| Error::Invalid("Supply --endpoint HOST:PORT or Configure endpoint".into()))?;
    let endpoint = endpoint.strip_prefix("http://").unwrap_or(&endpoint).parse()?;
    let server = Box::pin(services::serve(endpoint, storage, settings.host(controlled_clock)?, settings.services())).await?;
    let console = console.then(|| tracing_subscriber::fmt::layer().with_writer(io::stderr));
    let logging = tracing_subscriber::registry().with(filter).with(console).with(server.status().layer());
    if let Err(error) = tracing::subscriber::set_global_default(logging) {
        server.close().await?;
        return Err(Error::Invalid(format!("Start Diagnostic Logging: {error}")));
    }
    Ok(server)
}

/* === Private Functions === */

/// Resolves when a service manager or container asks the host to stop.
async fn terminated() -> io::Result<()> {
    #[cfg(unix)]
    {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?.recv().await;
        Ok(())
    }
    #[cfg(not(unix))]
    std::future::pending().await
}

/* === Tests === */
