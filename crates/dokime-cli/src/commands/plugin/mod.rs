/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Plugin Commands

/* === Modules === */

mod bundle;
mod check;
mod dev;
mod inspect;
pub(super) mod install;
mod list;
mod new;
pub(super) mod project;
pub(super) mod register;
mod remove;
mod secrets;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::pin::Pin;

// Third Party Imports

// Local Imports
use crate::{Result, settings::Settings};
use dokime_client_internal::{Client, PluginEntry, PluginsGetOptions, PluginsWatchOptions};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

#[derive(clap::Subcommand)]
pub(crate) enum Command {
    /// Create a Plugin Project From an SDK Starter.
    New(new::Args),
    /// Run a Plugin Against a Disposable Development Host.
    Dev(dev::Args),
    /// Check a Plugin Folder's Declarations Without Installing It.
    Check(check::Args),
    /// Print the JSON Schema of dokime.toml.
    Schema,
    /// Remove an Installed or Registered Plugin.
    Remove(remove::Args),
    /// Inspect the Secrets a Plugin Declares.
    Secrets(secrets::Args),
    /// List Installed and Registered Plugins.
    List(list::Args),
    /// Bundle a Plugin Folder Into a .dokime File.
    Bundle(bundle::Args),
    /// Read a Plugin's Declarations Without Installing It.
    Inspect(inspect::Args),

    /// Register a Remote gRPC Plugin by Address.
    Register(register::Args),

    /// Install a Managed Plugin Bundle.
    Install(install::Args),
}

/* === Traits === */

/* === Implementations === */

impl Command {
    pub(crate) fn action(&self) -> &'static str {
        match self {
            Self::New(_) => "Create Plugin Project",
            Self::Dev(_) => "Develop Plugin",
            Self::Check(_) => "Check Plugin",
            Self::Schema => "Print Plugin Project Schema",
            Self::Bundle(_) => "Bundle Plugin",
            Self::Inspect(_) => "Inspect Plugin",
            Self::Register(_) => "Register Plugin",
            Self::Install(_) => "Install Plugin",
            Self::List(_) => "List Plugins",
            Self::Remove(_) => "Remove Plugin",
            Self::Secrets(_) => "Manage Plugin Secrets",
        }
    }

    pub(super) fn admit(&self, policy: &dokime_runtime::policy::Policy) -> Result<()> {
        if matches!(self, Self::Install(_) | Self::Register(_) | Self::Dev(_) | Self::Remove(_)) {
            policy.require_plugin_install().map_err(dokime_runtime::Error::from)?;
        }
        Ok(())
    }

    /// Commands That Work on a Local Project Folder and Never Reach a Paired Host.
    pub(super) fn local(&self) -> bool {
        matches!(self, Self::New(_) | Self::Dev(_) | Self::Check(_) | Self::Schema | Self::Bundle(_))
    }
}

/* === Public Functions === */

/// A Plain Function, Not an Async One: Its Frame, Which Holds Every Arm's Future Before It Moves to the Heap in Debug
/// Builds, Is Gone Before the Selected Command Polls, So Windows' 1 MiB Main Stack Only Carries the Running Command.
pub(crate) fn run(command: Command, endpoint: Option<String>, settings: Settings) -> Pin<Box<dyn Future<Output = Result<()>> + Send>> {
    match command {
        Command::New(args) => Box::pin(new::run(args, settings)),
        Command::Dev(args) => Box::pin(dev::run(args, settings)),
        Command::Check(args) => Box::pin(check::run(args, endpoint, settings)),
        Command::Schema => Box::pin(async {
            crate::output::line(format!("{:#}", dokime_packaging::project::manifest_schema()))?;
            Ok(())
        }),
        Command::Remove(args) => Box::pin(remove::run(args, endpoint, settings)),
        Command::Secrets(args) => Box::pin(secrets::run(args, endpoint, settings)),
        Command::List(args) => Box::pin(list::run(args, endpoint, settings)),
        Command::Bundle(args) => Box::pin(bundle::run(args, endpoint, settings)),
        Command::Inspect(args) => Box::pin(inspect::run(args, endpoint, settings)),
        Command::Register(args) => Box::pin(register::run(args, endpoint, settings)),
        Command::Install(args) => Box::pin(install::run(args, endpoint, settings)),
    }
}

/* === Private Functions === */

async fn await_ready(client: &Client, entry: PluginEntry, settings: &Settings, action: &str) -> Result<PluginEntry> {
    let name = entry.name.clone();
    let watch = client
        .plugins
        .watch_with(PluginsWatchOptions {
            name: Some(name.clone()),
            context: settings.context()?,
            ..Default::default()
        })
        .await?;
    let mut readiness = (Some(entry), client, name, settings, action, watch);
    let result = dokime_runtime::await_plugin_ready(
        &mut readiness,
        |(initial, client, name, settings, action, _)| {
            Box::pin(async move {
                if initial.is_some() {
                    return Ok(initial.take());
                }
                let response = client
                    .plugins
                    .get_with(
                        name.clone(),
                        PluginsGetOptions {
                            context: settings.context()?,
                            ..Default::default()
                        },
                    )
                    .await?;
                let entry = response.entry.ok_or_else(|| format!("{action}: Plugin Entry Was Removed"))?;
                Ok(Some(entry))
            })
        },
        |(_, _, _, _, _, watch)| Box::pin(async move { Ok(watch.next().await?.is_some()) }),
        |entry| {
            let summary = list::summary(&entry);
            let Some(mut failure) = entry.failure else {
                return Some(format!("{action} {summary}: Restart the Plugin and Check Its Status").into());
            };
            failure.message = format!("{action} {summary}: {}", failure.message);
            Some(dokime_runtime::Error::Plugin(Box::new(failure)).into())
        },
        || format!("{action}: Plugin Watch Closed Before Readiness").into(),
    )
    .await;
    drop(readiness);
    result
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::{
        fs::{self, File},
        path::Path,
    };

    use clap::Parser;
    use dokime_packaging::project::PluginProject;
    use harmos_runtime::bundle::{Bundle, Identity, Limits};

    use crate::{Result, cli::Cli, commands, settings::Settings};

    #[test]
    fn remote_plugins_register_and_bundles_install() {
        let cli = Cli::try_parse_from(["dokime", "plugin", "register", "http://127.0.0.1:7001", "--json"]).unwrap();
        assert!(matches!(cli.command, Some(commands::Command::Plugin(super::Command::Register(_)))));
        let cli = Cli::try_parse_from(["dokime", "plugin", "install", "plugin.dokime"]).unwrap();
        assert!(matches!(cli.command, Some(commands::Command::Plugin(super::Command::Install(_)))));
        assert!(Cli::try_parse_from(["dokime", "plugin", "add", "http://127.0.0.1:7001"]).is_err());
    }

    #[test]
    fn policy_refuses_install_before_upload_or_launch() {
        use dokime_runtime::policy::{INSTALL_DISABLED, Policy};

        for (action, input) in [("install", "sample.dokime"), ("register", "http://127.0.0.1:7001"), ("dev", "sample.dokime")] {
            let cli = Cli::try_parse_from(["dokime", "plugin", action, input]).unwrap();
            let Some(commands::Command::Plugin(command)) = cli.command else { panic!() };
            assert_eq!(command.admit(&Policy::locked()).unwrap_err().to_string(), INSTALL_DISABLED);
            command.admit(&Policy::default()).unwrap();
        }
    }

    #[test]
    fn authoring_commands_live_under_plugin() {
        let cli = Cli::try_parse_from(["dokime", "plugin", "dev", "example.dokime"]).unwrap();
        assert!(matches!(cli.command, Some(commands::Command::Plugin(super::Command::Dev(_)))));
        let cli = Cli::try_parse_from(["dokime", "plugin", "check"]).unwrap();
        assert!(matches!(cli.command, Some(commands::Command::Plugin(super::Command::Check(_)))));
        let cli = Cli::try_parse_from(["dokime", "plugin", "new"]).unwrap();
        assert!(matches!(cli.command, Some(commands::Command::Plugin(super::Command::New(_)))));
        for retired in [&["dokime", "dev", "."][..], &["dokime", "new"], &["dokime", "plugin", "dev", "--plugin", "."]] {
            assert!(Cli::try_parse_from(retired).is_err());
        }
    }

    #[test]
    fn bundle_requires_a_project_folder_and_rejects_removed_flags() {
        assert!(Cli::try_parse_from(["dokime", "plugin", "bundle", "project", "--out", "plugin.dokime"]).is_ok());
        assert!(Cli::try_parse_from(["dokime", "plugin", "bundle", "--executable", "plugin", "--out", "plugin.dokime"]).is_err());
        assert!(Cli::try_parse_from(["dokime", "plugin", "bundle", "project", "--asset", "asset", "--out", "plugin.dokime"]).is_err());
    }

    #[tokio::test]
    async fn created_starters_resolve_native_metadata_and_asset_inputs() -> Result<()> {
        let root = tempfile::tempdir()?;
        for language in ["python", "rust", "csharp", "cpp"] {
            let destination = root.path().join(language);
            let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize()?;
            let arguments = vec![
                "dokime".into(),
                "plugin".into(),
                "new".into(),
                destination.to_string_lossy().into_owned(),
                "--lang".into(),
                language.into(),
                "--from".into(),
                repository.to_string_lossy().into_owned(),
            ];
            let cli = Cli::try_parse_from(arguments).unwrap();
            commands::run(cli.command.unwrap(), None, Settings::default()).await?;
            let project = PluginProject::read(&destination)?;
            project.validate_inputs()?;
            let metadata = project.resolve_metadata("")?;
            assert!(metadata.version.is_some());
            assert!(metadata.description.is_some());
            assert!(!metadata.authors.unwrap_or_default().is_empty());
            assert!(metadata.license.is_some());
            assert!(metadata.repository.is_some());
            let icon = metadata.icon.ok_or("Create Starter: Include Its Plugin Icon")?;
            assert!(project.path(&icon)?.is_file());
        }
        Ok(())
    }

    #[test]
    fn launch_folder_round_trip_runs_the_native_interpreter_in_its_root() -> dokime_packaging::Result<()> {
        // Bundle a Script With an External Interpreter.
        let parent = tempfile::tempdir()?;
        let root = parent.path().join("plugin");
        fs::create_dir(&root)?;
        fs::write(
            root.join("dokime.toml"),
            r#"[plugin]
[scripts]
launch = ["python", "-c", "from pathlib import Path; print(Path('payload.bin').read_bytes().hex())"]
"#,
        )?;
        fs::write(root.join("payload.bin"), [2, 3, 5, 7])?;
        let project = PluginProject::read(&root)?;
        let identity = Identity {
            name: "launch_fixture".into(),
            version: "1.0.0".parse()?,
            description: String::new(),
            package: Default::default(),
        };
        let bytes = dokime_packaging::bundle::create_project(&project, identity, None)?;
        let bundle = Bundle::inspect(&bytes, Limits::default())?;

        // Launch the Extracted Project in Its Own Working Directory.
        let extracted = bundle.extract(parent.path())?;
        let project = PluginProject::read(extracted.path())?;
        let launch = project.manifest.scripts.launch.as_deref().ok_or("Run Plugin: Retain Its Launch Command")?;
        let mut command = dokime_runtime::PluginProcess::command(&project, launch)?;
        let output = command.output()?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(String::from_utf8(output.stdout)?.trim(), "02030507");
        Ok(())
    }

    #[test]
    fn launch_folder_inventory_excludes_external_runtime_images() -> dokime_packaging::Result<()> {
        // Prepare an External Runtime Above the Bundle's File Bound
        let parent = tempfile::tempdir()?;
        let runtime = File::create(parent.path().join("interpreter"))?;
        runtime.set_len(Limits::default().file_bytes as u64 + 1)?;
        let root = parent.path().join("plugin");
        fs::create_dir(&root)?;
        fs::write(root.join("dokime.toml"), "[plugin]\n[scripts]\nlaunch = ['interpreter', 'payload.bin']\n")?;
        fs::write(root.join("payload.bin"), [2, 3, 5, 7])?;

        // Bundle Only the Plugin's Sources
        let project = PluginProject::read(&root)?;
        let identity = Identity {
            name: "launch_fixture".into(),
            version: "1.0.0".parse()?,
            description: String::new(),
            package: Default::default(),
        };
        let bytes = dokime_packaging::bundle::create_project(&project, identity, None)?;
        let bundle = Bundle::inspect(&bytes, Limits::default())?;
        assert_eq!(bundle.manifest().launch, project.manifest.scripts.launch);
        assert_eq!(bundle.file("payload.bin"), Some([2, 3, 5, 7].as_slice()));
        Ok(())
    }
}
