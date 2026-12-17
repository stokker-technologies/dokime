/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Start a Disposable Application with One Plugin

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    env::{self, consts::EXE_SUFFIX},
    ffi::OsStr,
    fs, future,
    io::{self, Write},
    path::{Path, PathBuf},
    process::Stdio,
};

// Third Party Imports
use tempfile::Builder;
use tokio::{
    io::{AsyncReadExt, stdin},
    process::{Child, Command},
    time,
};

// Local Imports
use crate::{Result, error::Error, settings::Settings};
use dokime_packaging::bundle::{self, DevelopmentInput};
use dokime_runtime::{PluginProcess, STOP_GRACE, process, services};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(clap::Args)]
pub(crate) struct Args {
    #[arg(long, help = "Bundle File or Plugin Folder Containing dokime.toml")]
    plugin: PathBuf,

    #[arg(long, help = "Start the Host and Plugin Without Looking for a Desktop")]
    no_desktop: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(crate) async fn run(args: Args, mut settings: Settings) -> Result<()> {
    // Classify Before Opening a Disposable Host
    let input = bundle::development_input(&args.plugin)?;
    let plugin = args.plugin.canonicalize()?;
    let root = Builder::new().prefix("dokime-dev-").tempdir()?;
    settings.remote = None;
    settings.pairing = None;
    settings.endpoint = None;
    settings.storage = None;
    settings.credential_namespace =
        root.path().file_name().ok_or("Develop Plugin: Name the Temporary Root")?.to_string_lossy().into_owned();
    let credentials = settings.credentials()?;
    let mut server = None;
    let mut process = None;
    let mut desktop = None;
    let mut stdin = stdin();
    let mut buffer = [0; 1];

    // Start Through the Server Command and the Existing Plugin Commands
    let result: Result<()> = async {
        let endpoint = {
            let activate = async {
                let project = if input == DevelopmentInput::Project {
                    Some(super::plugin::project::prepare(&plugin).await?)
                } else { None };
                let started = super::server::start(root.path(), Some("127.0.0.1:0".into()), false, None, &settings, true).await?;
                let endpoint = format!("http://{}", started.endpoint());
                server = Some(started);
                match input {
                    DevelopmentInput::Bundle => {
                        super::plugin::install::attach(&plugin, Some(endpoint.clone()), &settings, None).await?;
                    }
                    DevelopmentInput::Project => {
                        process = Some(PluginProcess::start(&plugin, true, &settings.placement()).await?);
                        let description = process.as_mut().ok_or("Develop Plugin: Retain Its Process")?.describe().await?;
                        project.as_ref().ok_or("Develop Plugin: Retain Its Manifest")?.resolve_metadata(&description.version)?;
                        let url = process.as_ref().ok_or("Develop Plugin: Retain Its Process")?.endpoint().to_owned();
                        super::plugin::register::attach(url, Some(endpoint.clone()), &settings, None).await?;
                    }
                }
                Ok::<_, Error>(endpoint)
            };
            tokio::pin!(activate);
            loop {
                tokio::select! {
                    result = &mut activate => break result?,
                    result = tokio::signal::ctrl_c() => { result?; return Ok(()); }
                    result = stdin.read(&mut buffer) => { if result? == 0 { return Ok(()); } }
                }
            }
        };
        println!("{endpoint}");
        println!("Data Root: {}", root.path().display());
        let installs = env::var_os("LOCALAPPDATA").filter(|_| cfg!(windows)).map(PathBuf::from);
        let search = env::var_os("PATH").unwrap_or_default();
        if let Some(executable) = desktop_executable(&env::current_exe()?, &search, installs.as_deref(), args.no_desktop) {
            eprintln!("Desktop: {}", executable.display());
            let mut command = process::command(executable);
            command
                .args(["--endpoint", &endpoint, "--shutdown-stdin"])
                .env("DOKIME_CREDENTIAL_NAMESPACE", &settings.credential_namespace)
                .env_remove("DOKIME_REMOTE")
                .stdin(Stdio::piped());
            desktop = Some(Command::from(command).kill_on_drop(true).spawn()?);
        } else if !args.no_desktop {
            eprintln!("Desktop Unavailable: No Installed Desktop Beside the CLI, on PATH or Under LOCALAPPDATA; Started the Host Only");
        }
        io::stdout().flush()?;
        loop {
            tokio::select! {
                result = tokio::signal::ctrl_c() => { result?; break; }
                result = stdin.read(&mut buffer) => { if result? == 0 { break; } }
                result = async {
                    match desktop.as_mut() {
                        Some(desktop) => desktop.wait().await,
                        None => future::pending().await,
                    }
                } => {
                    let status = result?;
                    if !status.success() {
                        return Err(format!("Develop Plugin: Desktop Exited with {status}; Inspect Its Console Logs or Run with --no-desktop").into());
                    }
                    break;
                }
            }
        }
        Ok(())
    }
    .await;

    // Stop Every Started Owner Before Removing Its Credentials and Root
    let desktop_closed = match desktop.as_mut() {
        Some(desktop) => close_desktop(desktop).await.map_err(dokime_runtime::Error::from),
        None => Ok(()),
    };
    drop(desktop);
    let closed = match server {
        Some(server) => server.close().await,
        None => Ok(()),
    };
    let stopped = match process.as_mut() {
        Some(process) => process.close().await,
        None => Ok(()),
    };
    drop(process);
    let removed = if root.path().join("backend-id").exists() { services::remove_credentials(root.path(), &credentials) } else { Ok(()) };
    if let Err(error) = desktop_closed.and(closed).and(stopped).and(removed) {
        let retained = root.keep();
        return Err(
            format!("Develop Plugin: {result:?}; Cleanup Failed: {error}; Inspect the Retained Root at {}", retained.display()).into()
        );
    }
    root.close()?;
    result
}

/* === Private Functions === */

// Find an Installed Desktop of Any Distribution Identifier: Beside the CLI, on PATH, Then Under LOCALAPPDATA.
fn desktop_executable(cli: &Path, search: &OsStr, installs: Option<&Path>, no_desktop: bool) -> Option<PathBuf> {
    if no_desktop {
        return None;
    }
    let name = format!("dokime-gui{EXE_SUFFIX}");
    let installed = installs.and_then(|installs| fs::read_dir(installs).ok()).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut installed: Vec<_> = installed.filter(|directory| directory.join("distribution.json").is_file()).collect();
    installed.sort();
    cli.parent()
        .map(Path::to_path_buf)
        .into_iter()
        .chain(env::split_paths(search))
        .chain(installed)
        .map(|directory| directory.join(&name))
        .find(|desktop| desktop.is_file())
}

async fn close_desktop(desktop: &mut Child) -> io::Result<()> {
    drop(desktop.stdin.take());
    match time::timeout(STOP_GRACE, desktop.wait()).await {
        Ok(result) => {
            result?;
        }
        Err(_) => {
            desktop.kill().await?;
        }
    }
    Ok(())
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::{env::consts::EXE_SUFFIX, fs, path::Path};

    use tempfile::tempdir;

    use super::desktop_executable;
    use crate::Result;

    #[test]
    fn desktop_lookup_prefers_the_cli_sibling_then_path_then_installs() -> Result<()> {
        let root = tempdir()?;
        let [bin, path, installs] = ["bin", "path", "installs"].map(|name| root.path().join(name));
        let branded = installs.join("com.example.testhub");
        let foreign = installs.join("com.example.other");
        for directory in [&bin, &path, &branded, &foreign] {
            fs::create_dir_all(directory)?;
        }
        let desktop = |directory: &Path| directory.join(format!("dokime-gui{EXE_SUFFIX}"));
        let cli = bin.join(format!("dokime{EXE_SUFFIX}"));
        let search = path.clone().into_os_string();
        let lookup = |no_desktop| desktop_executable(&cli, &search, Some(&installs), no_desktop);
        fs::write(root.path().join(format!("dokime-gui{EXE_SUFFIX}")), b"other location")?;
        fs::write(desktop(&foreign), b"no distribution")?;
        assert!(lookup(false).is_none());
        fs::write(desktop(&branded), b"installed desktop")?;
        fs::write(branded.join("distribution.json"), b"{}")?;
        assert_eq!(lookup(false), Some(desktop(&branded)));
        fs::write(desktop(&path), b"desktop on path")?;
        assert_eq!(lookup(false), Some(desktop(&path)));
        fs::write(desktop(&bin), b"desktop fixture")?;
        assert_eq!(lookup(false), Some(desktop(&bin)));
        assert!(lookup(true).is_none());
        Ok(())
    }
}
