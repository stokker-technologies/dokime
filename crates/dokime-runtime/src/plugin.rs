/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Execution Host

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    future::Future,
    num::{NonZeroU32, NonZeroUsize},
    path::{Path, PathBuf},
    pin::Pin,
    process::Command,
    result,
    time::Duration,
};

// Third Party Imports
use harmos_operations::plugins::Delete;
use harmos_protocol::plugin::instance_client::InstanceClient;
use harmos_protocol::plugin::{InstanceGetRequest, InstanceGetResponse};
use harmos_runtime::bundle::validate_launch;
use harmos_runtime::operations::ProtobufOperation;
use harmos_runtime::plugin::grpc::{GrpcPluginPolicy, GrpcPluginSettings, Managed, OutputTail, Started};
use tonic::transport::{Channel, Endpoint};

// Local Imports
use crate::{Error, Result};
use dokime_packaging::project::PluginProject;
use harmos_protocol::host::{PluginEntry, PluginState};

/* === Constants === */

/// The Plugins Operation Timeout: It Bounds a Plugin Connection and a Whole Managed Plugin Teardown.
pub const PLUGINS_TIMEOUT: Duration = <Delete as ProtobufOperation>::POLICY.timeout;

/// The Bound of Each Teardown Phase: Settle, Stop and Exit, Then Kill and Reap.
pub const STOP_GRACE: Duration = PLUGINS_TIMEOUT.checked_div(3).unwrap();

/// The Default Startup Deadline of a Plugin: Start, Describe and Load.
///
/// A first start may build the plugin's environment, so it allows far longer than one operation.
pub const PLUGIN_LOAD: Duration = Duration::from_secs(300);

/// The Default Interval Window: How Much Sampling Time One Host Grant Covers.
///
/// Longer windows batch more samples per message and stored row; shorter ones deliver live
/// samples sooner. A stream whose observer names a window setting takes that plugin setting instead.
pub const INTERVAL_WINDOW: Duration = Duration::from_millis(100);

/// How Many Window Lengths an Interval Demand May Fall Behind Before Skipping Stale Samples.
///
/// Skipped samples leave an explicit gap and publication resumes. Three consecutive lagging wakes
/// fail the demand; a timely wake resets that count.
pub const INTERVAL_LAG: NonZeroU32 = NonZeroU32::new(10).unwrap();

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(Clone)]
pub struct PlacementSettings {
    pub reconnect_delay: Duration,
    pub stream_window: NonZeroUsize,

    /// Sampling Time One Interval Window Covers, Unless a Stream's Window Setting Overrides It.
    pub interval_window: Duration,

    /// Window Lengths Before Skipping Stale Samples; Three Consecutive Lagging Wakes Fail, Default [`INTERVAL_LAG`].
    pub interval_lag: NonZeroU32,

    pub message_bytes: NonZeroUsize,

    /// Startup Deadline of a Plugin: Start, Describe and Load, Default [`PLUGIN_LOAD`].
    pub plugin_load: Duration,
}

/// A Plugin Started by This Process, Such as a Development Server or a Bundle Inspection, on the Library's Managed Launch.
pub struct PluginProcess {
    started: Option<Started>,
    endpoint: String,
    remote: bool,
    settings: PlacementSettings,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl PluginProcess {
    pub async fn start(executable: &Path, remote: bool, settings: &PlacementSettings) -> Result<Self> {
        Self::start_with_environment(executable, remote, settings, &[]).await
    }
    pub async fn start_with_environment(
        executable: &Path, remote: bool, settings: &PlacementSettings, environment: &[(String, String)],
    ) -> Result<Self> {
        let mut managed = if executable.is_dir() {
            let project = PluginProject::read(executable).map_err(|source| Error::Invalid(source.to_string()))?;
            match project.manifest.scripts.launch.as_deref() {
                Some(launch) => {
                    project.validate_inputs().map_err(|source| Error::Invalid(source.to_string()))?;
                    Self::managed(&project, launch)?
                }
                None => Managed {
                    executable: project.executable().map_err(|source| Error::Invalid(source.to_string()))?,
                    arguments: Vec::new(),
                    directory: Some(project.root.clone()),
                    environment: BTreeMap::new(),
                },
            }
        } else {
            Managed {
                executable: executable.to_path_buf(),
                arguments: Vec::new(),
                directory: None,
                environment: BTreeMap::new(),
            }
        };
        // A Project Launcher Such as `uv run` Uses the Plugin Project's Own Environment, Not the One Dokime Runs In.
        if let Some(root) = &managed.directory {
            managed.environment.insert("DOKIME_PLUGIN_ROOT".into(), Some(root.canonicalize()?.into_os_string()));
        }
        managed.environment.insert("UV_PROJECT_ENVIRONMENT".into(), None);
        managed.environment.extend(environment.iter().map(|(name, value)| (name.into(), Some(value.into()))));
        let owner = managed.executable.display().to_string();
        let started = managed
            .start(&owner, OutputTail::default(), settings.plugin_load, STOP_GRACE)
            .await
            .map_err(|source| failure("Start Plugin", &source))?;
        Ok(Self {
            endpoint: started.endpoint().to_owned(),
            started: Some(started),
            remote,
            settings: settings.clone(),
        })
    }
    pub fn command(project: &PluginProject, arguments: &[String]) -> Result<Command> {
        validate_launch(arguments).map_err(|source| Error::Invalid(source.to_string()))?;
        let program = &arguments[0];
        let executable = if program.contains(['/', '\\']) {
            project.path(Path::new(program)).map_err(|source| Error::Invalid(source.to_string()))?
        } else {
            program.into()
        };
        let mut command = crate::process::command(executable);
        command.args(&arguments[1..]).current_dir(&project.root).env_remove("UV_PROJECT_ENVIRONMENT");
        Ok(command)
    }
    /// The Project's Launch Command as a Managed Placement: a Bare Program Is Found on PATH.
    fn managed(project: &PluginProject, arguments: &[String]) -> Result<Managed> {
        validate_launch(arguments).map_err(|source| Error::Invalid(source.to_string()))?;
        let program = &arguments[0];
        let executable = if program.contains(['/', '\\']) {
            project.path(Path::new(program)).map_err(|source| Error::Invalid(source.to_string()))?
        } else {
            on_path(program).ok_or_else(|| {
                Error::Invalid(format!("Start Plugin: Install {program} and Put It on PATH, or Correct dokime.toml, Then Retry"))
            })?
        };
        Ok(Managed {
            executable,
            arguments: arguments[1..].iter().map(OsString::from).collect(),
            directory: Some(project.root.clone()),
            environment: BTreeMap::new(),
        })
    }
    pub async fn describe(&self) -> Result<InstanceGetResponse> {
        describe_plugin(&self.endpoint, &self.settings).await
    }
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
    pub fn id(&self) -> u32 {
        self.started.as_ref().and_then(Started::id).unwrap_or_default()
    }
    /// Stop the Plugin, Then Reap Its Process Tree; a Plugin Serving Remote Placements Is Killed Once Stop Returns.
    pub async fn close(&mut self) -> Result<()> {
        let Some(started) = self.started.take() else {
            return Ok(());
        };
        let exit = if self.remote { Duration::ZERO } else { STOP_GRACE };
        started.close(exit, STOP_GRACE).await.map_err(|source| failure("Close Plugin", &source))
    }
}

/* === Public Functions === */

/// Wait for an Entry to Become Ready Using the Caller's Existing Watch and Error Boundary.
/// Callback Futures Borrow Only the Explicit State and Remain Send Across Read and Watch Awaits.
pub async fn await_plugin_ready<S, E>(
    state: &mut S,
    mut read: impl for<'a> FnMut(&'a mut S) -> Pin<Box<dyn Future<Output = result::Result<Option<PluginEntry>, E>> + Send + 'a>>,
    mut changed: impl for<'a> FnMut(&'a mut S) -> Pin<Box<dyn Future<Output = result::Result<bool, E>> + Send + 'a>>,
    unavailable: impl Fn(PluginEntry) -> Option<E>, closed: impl Fn() -> E,
) -> result::Result<PluginEntry, E> {
    loop {
        if let Some(entry) = read(state).await? {
            match PluginState::try_from(entry.state) {
                Ok(PluginState::Ready) => return Ok(entry),
                Ok(PluginState::Unavailable | PluginState::Offline | PluginState::Stopped) => {
                    if let Some(error) = unavailable(entry) {
                        return Err(error);
                    }
                }
                _ => (),
            }
        }
        if !changed(state).await? {
            return Err(closed());
        }
    }
}

pub async fn describe_plugin(endpoint: &str, settings: &PlacementSettings) -> Result<InstanceGetResponse> {
    let mut client = connect(endpoint, settings).await?;
    let response = client
        .get(InstanceGetRequest {
            revision: 1,
            host: "dokime".into(),
            host_version: env!("CARGO_PKG_VERSION").into(),
        })
        .await?;
    Ok(response.into_inner())
}

/// The gRPC Plugin Policies: Each Plugin Load, and Its Single Attempt, Is Bounded by the Placement's Startup Deadline.
pub fn plugin_settings(placement: &PlacementSettings) -> GrpcPluginSettings {
    let mut policy = GrpcPluginPolicy::default();
    policy.load.timeout = placement.plugin_load;
    policy.load.attempt_timeout = placement.plugin_load;
    GrpcPluginSettings { policy, ..Default::default() }
}

/* === Private Functions === */

/// A Failed Plugin Process, With the Exit Status and Standard-Error Tail Harmos Kept So the Cause Reaches the Caller.
fn failure(action: &str, source: &harmos_runtime::plugin::grpc::Error) -> Error {
    // The Message Already Names the Process and Its Exit Status; the Diagnostics Add the Standard-Error Tail.
    let tail = source.diagnostics().map(|diagnostics| match diagnostics.find("standard error tail") {
        Some(start) => diagnostics[start..].to_owned(),
        None => "the plugin wrote nothing to standard error".to_owned(),
    });
    match tail {
        Some(tail) => Error::Invalid(format!("{action}: {source}\n{tail}")),
        None => Error::Invalid(format!("{action}: {source}")),
    }
}

/// The First Executable Named `program` in a PATH Directory.
fn on_path(program: &str) -> Option<PathBuf> {
    let names = [OsString::from(program), OsString::from(format!("{program}{}", env::consts::EXE_SUFFIX))];
    env::split_paths(&env::var_os("PATH")?)
        .flat_map(|directory| names.iter().map(move |name| directory.join(name)))
        .find(|path| path.is_file())
}

async fn connect(endpoint: &str, settings: &PlacementSettings) -> Result<InstanceClient<Channel>> {
    let endpoint = Endpoint::from_shared(endpoint.to_owned())
        .map_err(|error| Error::Invalid(format!("Supply a Valid Plugin URL: {error}")))?
        .connect_timeout(PLUGINS_TIMEOUT);
    let channel = endpoint.connect().await?;
    Ok(InstanceClient::new(channel)
        .max_decoding_message_size(settings.message_bytes.get())
        .max_encoding_message_size(settings.message_bytes.get()))
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use std::{collections::VecDeque, ffi::OsStr, fs, future};

    use dokime_packaging::project::PluginProject;
    use harmos_protocol::host::{PluginEntry, PluginState};

    use super::{PluginProcess, await_plugin_ready};
    use crate::{Error, Result};

    #[tokio::test]
    async fn entry_readiness_observes_transitions_and_returns_the_ready_entry() {
        let states = [PluginState::Unspecified, PluginState::Connecting, PluginState::Ready];
        let entries = states.map(|state| PluginEntry {
            state: state as i32,
            name: "fixture".into(),
            ..Default::default()
        });
        let expected = entries[2].clone();
        let mut readiness = (VecDeque::from(entries), 0);
        let entry = await_plugin_ready(
            &mut readiness,
            |(entries, _)| Box::pin(future::ready(Ok(entries.pop_front()))),
            |(_, changes)| {
                *changes += 1;
                Box::pin(future::ready(Ok(true)))
            },
            |_| Some("unavailable"),
            || "closed",
        )
        .await
        .unwrap();
        assert_eq!(entry, expected);
        assert_eq!(readiness.1, 2);
    }

    #[tokio::test]
    async fn entry_readiness_refuses_terminal_states_without_waiting() {
        for mut state in [PluginState::Unavailable, PluginState::Offline, PluginState::Stopped] {
            let result = await_plugin_ready(
                &mut state,
                |state| {
                    Box::pin(future::ready(Ok(Some(PluginEntry {
                        state: *state as i32,
                        ..Default::default()
                    }))))
                },
                |_| panic!("Terminal Entries Must Not Wait"),
                |entry| Some(entry.state),
                || -1,
            )
            .await;
            assert_eq!(result, Err(state as i32));
        }
    }

    #[tokio::test]
    async fn entry_readiness_preserves_host_stopped_and_missing_entry_observation() {
        let mut entries = VecDeque::from([
            None,
            Some(PluginEntry {
                state: PluginState::Stopped as i32,
                ..Default::default()
            }),
            Some(PluginEntry {
                state: PluginState::Ready as i32,
                ..Default::default()
            }),
        ]);
        let result = await_plugin_ready(
            &mut entries,
            |entries| Box::pin(future::ready(Ok(entries.pop_front().unwrap()))),
            |_| Box::pin(future::ready(Ok(true))),
            |_| None,
            || "closed",
        )
        .await;
        assert_eq!(result.unwrap().state, PluginState::Ready as i32);
    }

    #[tokio::test]
    async fn entry_readiness_propagates_read_watch_and_closed_errors() {
        let result = await_plugin_ready(
            &mut (),
            |_| Box::pin(future::ready(Err("read"))),
            |_| Box::pin(future::ready(Ok(true))),
            |_| None,
            || "closed",
        )
        .await;
        assert_eq!(result, Err("read"));
        let result = await_plugin_ready(
            &mut (),
            |_| Box::pin(future::ready(Ok(None))),
            |_| Box::pin(future::ready(Err("watch"))),
            |_| None,
            || "closed",
        )
        .await;
        assert_eq!(result, Err("watch"));
        let result = await_plugin_ready(
            &mut (),
            |_| Box::pin(future::ready(Ok(None))),
            |_| Box::pin(future::ready(Ok(false))),
            |_| None,
            || "closed",
        )
        .await;
        assert_eq!(result, Err("closed"));
    }

    #[test]
    fn manifest_command_preserves_arguments_directory_and_environment() -> Result<()> {
        let root = tempfile::tempdir()?;
        fs::write(root.path().join("dokime.toml"), "[plugin]\n[scripts]\nlaunch = ['fixture', 'entry', 'argument with spaces']\n")?;
        let project = PluginProject::read(root.path()).map_err(|source| Error::Invalid(source.to_string()))?;
        let command = PluginProcess::command(&project, project.manifest.scripts.launch.as_deref().unwrap())?;
        assert_eq!(command.get_program(), OsStr::new("fixture"));
        assert_eq!(command.get_current_dir(), Some(project.root.as_path()));
        let arguments: Vec<_> = command.get_args().collect();
        assert_eq!(arguments, [OsStr::new("entry"), OsStr::new("argument with spaces")]);
        assert!(command.get_envs().any(|(name, value)| name == "UV_PROJECT_ENVIRONMENT" && value.is_none()));

        fs::write(root.path().join("dokime.toml"), "[plugin]\n[scripts]\nlaunch = ['./bin/interpreter', 'entry']\n")?;
        let project = PluginProject::read(root.path()).map_err(|source| Error::Invalid(source.to_string()))?;
        let command = PluginProcess::command(&project, project.manifest.scripts.launch.as_deref().unwrap())?;
        assert_eq!(command.get_program(), project.root.join("bin/interpreter").as_os_str());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn start_failure_reports_the_plugin_standard_error() -> Result<()> {
        use std::{num::NonZeroUsize, time::Duration};

        use super::{INTERVAL_LAG, INTERVAL_WINDOW, PLUGIN_LOAD, PlacementSettings};

        let root = tempfile::tempdir()?;
        let manifest = r#"[plugin]
[scripts]
launch = ["sh", "-c", "echo 'ModuleNotFoundError: No module named fixture' >&2; exit 3"]
"#;
        fs::write(root.path().join("dokime.toml"), manifest)?;
        let settings = PlacementSettings {
            reconnect_delay: Duration::from_millis(25),
            stream_window: NonZeroUsize::new(8).unwrap(),
            interval_window: INTERVAL_WINDOW,
            interval_lag: INTERVAL_LAG,
            message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
            plugin_load: PLUGIN_LOAD,
        };
        let Err(Error::Invalid(message)) = PluginProcess::start(root.path(), false, &settings).await else {
            panic!("A Plugin That Exits Before Announcing Must Fail to Start");
        };
        assert!(message.starts_with("Start Plugin: "), "{message}");
        assert!(message.contains("standard error tail (1 lines):\nModuleNotFoundError: No module named fixture"), "{message}");
        Ok(())
    }
}
