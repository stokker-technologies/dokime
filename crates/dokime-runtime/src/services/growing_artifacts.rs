/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Growing Artifacts Stay Visible, Grow and Always Close

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::{error::Error, num::NonZeroUsize, sync::Arc, time::Duration};

// Third Party Imports
use prost::Message;
use prost_types::Timestamp;
use sha2::{Digest, Sha256};
use tokio::sync::Notify;

// Local Imports
use crate::{CaptureSettings, ControlledClock, Host, HostSettings, PlacementSettings, services};
use dokime::plugin::State;
use dokime::templates::{Context, Step, Template};
use dokime::{Plugin, Suite};
use dokime_operations::host::ClientSettings;
use dokime_operations::host::content::{artifacts, growing};
use dokime_protocol::host::content::{ArtifactsListRequest, ArtifactsMoveRequest};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState, CaptureGap, CaptureGapReason, Origin, PluginRun, origin};
use dokime_storage::{Execution, ExecutionState, storage_defaults};
use dokime_test_support::credentials;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

type Proof<T = ()> = Result<T, Box<dyn Error>>;

/* === Structs === */

/// Lets the Test Open an Artifact While the Execution's Only Step Is Running.
#[derive(Default)]
struct Gate {
    running: Notify,
    released: Notify,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

pub(crate) fn settings() -> HostSettings {
    HostSettings {
        installation: None,
        placement: PlacementSettings {
            reconnect_delay: Duration::from_secs(1),
            stream_window: NonZeroUsize::new(8).unwrap(),
            interval_window: crate::INTERVAL_WINDOW,
            interval_lag: crate::INTERVAL_LAG,
            message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
            plugin_load: crate::PLUGIN_LOAD,
        },
        storage: storage_defaults(),
        clock: Arc::new(ControlledClock::new(1_000_000_000)),
        capture: CaptureSettings::default(),
        credentials: credentials::namespace(),
    }
}

pub(crate) fn operations() -> ClientSettings {
    ClientSettings {
        read_timeout: crate::PLUGINS_TIMEOUT,
        mutation_timeout: crate::PLUGINS_TIMEOUT,
        watch_timeout: harmos_protocol::policy::UNBOUNDED,
        max_cases: 1000,
        page_items: 50,
        message_bytes: 4 * 1024 * 1024,
        stream_buffer: 8,
    }
}

// An Admitted Plugin Run That Has Not Started Stays Open Across Restarts.
fn admit(host: &Host) -> Proof {
    host.store.create(&Execution {
        identifier: "execution".into(),
        cycle: "cycle".into(),
        origin: Some(Origin {
            kind: Some(origin::Kind::PluginRun(PluginRun {
                plugin: "plugin".into(),
                template: "template".into(),
                digest: vec![1],
                started_at: Some(Timestamp::default()),
                test_case: Some(Default::default()),
            })),
        }),
        ..Default::default()
    })?;
    Ok(())
}

fn scope(execution: &str) -> ArtifactScope {
    ArtifactScope {
        execution_id: Some(execution.into()),
        ..Default::default()
    }
}

async fn listed(host: &Host, execution: &str) -> Proof<Vec<ArtifactMetadata>> {
    let request = ArtifactsListRequest {
        scope: Some(scope(execution)),
        ..Default::default()
    };
    Ok(artifacts::list::handle(&host.assembly.as_ref().unwrap().context, request).await?.artifacts)
}

// How Long Storage Keeps a Production Whose Writer Went Away.
fn session_timeout() -> Duration {
    harmos_runtime::storage::StoragePolicy::default().file_session_timeout
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn hold(context: &Context) -> dokime::Result<()> {
    let gate = context.plugin::<Arc<Gate>>()?;
    gate.running.notify_one();
    gate.released.notified().await;
    Ok(())
}

/* === Tests === */

#[test]
fn a_growing_artifact_is_listed_with_its_live_size_until_it_closes() -> Proof {
    credentials::run(Box::pin(async {
        // Open a Growing Artifact on an Open Execution; It Is Listed at Once
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        admit(&host)?;
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::open_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        let opened = listed(&host, "execution").await?;
        assert_eq!(opened.len(), 1);
        assert_eq!((opened[0].state, opened[0].size_bytes), (ArtifactState::Growing as i32, 0));

        // Append Twice; the Listing Follows the Live Size and the Appends Raise No Runtime Change
        let mut changes = context.host.changes();
        changes.borrow_and_update();
        artifact.append(b"boot\n").await?;
        artifact.append(b"ready\n").await?;
        assert!(!changes.has_changed()?);
        let growing = listed(&host, "execution").await?;
        assert_eq!((growing[0].state, growing[0].size_bytes, growing[0].sha256.as_str()), (ArtifactState::Growing as i32, 11, ""));

        // Close It; the Complete Record Supersedes the Growing One
        let closed = artifact.close().await?;
        let complete = listed(&host, "execution").await?;
        assert_eq!(complete, vec![closed]);
        assert_eq!(complete[0].artifact_id, opened[0].artifact_id);
        assert_eq!(
            (complete[0].state, complete[0].size_bytes, complete[0].sha256.clone()),
            (ArtifactState::Complete as i32, 11, hex(&Sha256::digest(b"boot\nready\n")))
        );
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_moved_artifact_waits_for_its_writer_and_later_content_follows_it() -> Proof {
    credentials::run(Box::pin(async {
        // Refuse to Move an Artifact While It Grows
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        admit(&host)?;
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::continue_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"boot\n").await?;
        let moved = |filename: &str, request: &str| ArtifactsMoveRequest {
            name: String::new(),
            filename: filename.into(),
            request_id: request.into(),
        };
        let name = listed(&host, "execution").await?[0].artifact_id.clone();
        let request = ArtifactsMoveRequest {
            name: name.clone(),
            ..moved("logs/console.log", "early")
        };
        assert!(matches!(artifacts::move_to::handle(&context, request).await, Err(dokime_operations::Error::Precondition(_))));

        // Move It Once Complete; Only Its Path Changes
        let closed = artifact.close().await?;
        let request = ArtifactsMoveRequest {
            name: name.clone(),
            ..moved("logs/console.log", "move")
        };
        let answer = artifacts::move_to::handle(&context, request.clone()).await?.artifact.unwrap();
        assert_eq!(
            answer,
            ArtifactMetadata {
                filename: "logs/console.log".into(),
                ..closed
            }
        );
        assert_eq!(listed(&host, "execution").await?, vec![answer.clone()]);
        assert_eq!(artifacts::move_to::handle(&context, request).await?.artifact, Some(answer));

        // The Source's Next Bytes Continue It in Its New Place
        let mut artifact = growing::continue_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"ready\n").await?;
        let continued = artifact.close().await?;
        assert_eq!((continued.artifact_id, continued.filename.as_str(), continued.size_bytes), (name, "logs/console.log", 11));
        assert_eq!(listed(&host, "execution").await?.len(), 1);
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn sealing_closes_a_growing_artifact_its_holder_left_open() -> Proof {
    credentials::run(Box::pin(async {
        // Run a Plugin Step That Holds Its Execution Open
        let root = credentials::tempdir()?;
        let server = services::serve("127.0.0.1:0".parse()?, root.path(), settings(), operations()).await?;
        let client = dokime::client::connect_with(dokime::client::ConnectionSettings {
            target: Some(format!("http://{}", server.endpoint())),
            ..Default::default()
        })
        .await?;
        let gate = Arc::new(Gate::default());
        let template = Template {
            identifier: "hold".into(),
            label: "Hold".into(),
            steps: vec![Step::new("Hold", hold)],
            ..Template::of::<()>()
        };
        let plugin = Plugin {
            identifier: "growing_fixture".into(),
            state: State::new(gate.clone()),
            suites: vec![Suite {
                identifier: "growing_fixture.suite".into(),
                label: "Growing".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        };
        let registered = client.plugins().register(plugin).await?;
        let host = &server.host;
        let cases = client.cases().create::<()>([()]).await?;
        let cycle = client.cycle("Growing").await?;
        let execution = cycle.execution(&cases[0]).await?.identifier().to_owned();
        let run = host.start_execution(&execution, "").await?;
        gate.running.notified().await;

        // Leave an Artifact Growing When the Step Ends
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::open_artifact(&context, scope(&execution), "capture/console.log", "text/plain").await?;
        artifact.append(b"left open\n").await?;
        drop(artifact);
        gate.released.notify_one();

        // Sealing Closes It With Every Byte It Holds
        let result = run.wait().await?;
        assert_eq!(result.executions[0].state, ExecutionState::Sealed);
        let closed = listed(host, &execution).await?;
        assert_eq!(
            (closed[0].state, closed[0].size_bytes, closed[0].sha256.clone()),
            (ArtifactState::Complete as i32, 10, hex(&Sha256::digest(b"left open\n")))
        );
        drop(context);
        registered.unregister().await?;
        client.close().await?;
        server.close().await?;
        Ok(())
    }))
}

#[test]
fn a_host_restart_closes_an_abandoned_artifact_with_an_interruption_gap() -> Proof {
    credentials::run(Box::pin(async {
        // Abandon a Growing Artifact When the Host Stops
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        admit(&host)?;
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::open_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"before the restart\n").await?;
        drop((artifact, context));
        host.shutdown().await?;
        drop(host);

        // The Next Start Closes It With Its Durable Bytes
        let host = Host::open(root.path(), settings(), operations()).await?;
        let closed = listed(&host, "execution").await?;
        assert_eq!(
            (closed[0].state, closed[0].size_bytes, closed[0].sha256.clone()),
            (ArtifactState::Complete as i32, 19, hex(&Sha256::digest(b"before the restart\n")))
        );

        // And Records Where Its Bytes Stopped
        let gaps = host
            .execution("execution")?
            .evidence
            .iter()
            .filter(|evidence| evidence.kind == "capture:gap")
            .map(|evidence| CaptureGap::decode(evidence.payload.as_slice()))
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            gaps,
            vec![CaptureGap {
                path: "capture/console.log".into(),
                offset: 19,
                reason: CaptureGapReason::Interrupted as i32,
            }]
        );
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn an_idle_growing_artifact_keeps_its_writer_and_still_closes() -> Proof {
    credentials::run_paused(Box::pin(async {
        // Open a Growing Artifact, Then Leave It Without Appends Well Past the File Session Timeout
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        admit(&host)?;
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::open_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"boot\n").await?;
        tokio::time::pause();
        tokio::time::advance(session_timeout() * 6).await;
        tokio::time::resume();

        // Its Writer Lives as Long as It Does, So It Appends and Closes With Every Byte
        artifact.append(b"ready\n").await?;
        let closed = artifact.close().await?;
        assert_eq!(
            (closed.state, closed.size_bytes, closed.sha256),
            (ArtifactState::Complete as i32, 11, hex(&Sha256::digest(b"boot\nready\n")))
        );
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_continued_artifact_keeps_every_byte_across_a_close_and_a_lost_writer() -> Proof {
    credentials::run_paused(Box::pin(async {
        // A Source's Artifact Closes, Then Its Next Bytes Continue It Rather Than Starting Another
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        admit(&host)?;
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::continue_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"first\n").await?;
        let first = artifact.close().await?;
        let mut artifact = growing::continue_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"kept\n").await?;

        // Its Writer Goes Away and Storage Gives Up on It; Continuing Closes It With Its Durable Bytes and Carries Them Forward
        drop(artifact);
        tokio::time::pause();
        tokio::time::advance(session_timeout() * 2).await;
        tokio::time::resume();
        let mut artifact = growing::continue_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"more\n").await?;
        let closed = artifact.close().await?;
        assert_eq!((closed.artifact_id, closed.size_bytes), (first.artifact_id, 16));
        assert_eq!(listed(&host, "execution").await?.len(), 1);
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn settling_closes_an_artifact_storage_abandoned() -> Proof {
    credentials::run_paused(Box::pin(async {
        // Let Storage Abandon a Growing Artifact Whose Writer Went Away
        let root = credentials::tempdir()?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        admit(&host)?;
        let context = host.assembly.as_ref().unwrap().context.clone();
        let mut artifact = growing::open_artifact(&context, scope("execution"), "capture/console.log", "text/plain").await?;
        artifact.append(b"kept\n").await?;
        drop(artifact);
        tokio::time::pause();
        tokio::time::advance(session_timeout() * 2).await;
        tokio::time::resume();

        // The Listing Still Shows the Bytes Storage Retained
        assert_eq!(listed(&host, "execution").await?[0].size_bytes, 5);

        // Settling Closes It With Those Bytes, So It No Longer Blocks Export, and Records Where Its Bytes Stop
        growing::settle(&context, "execution").await?;
        let closed = listed(&host, "execution").await?;
        assert_eq!((closed[0].state, closed[0].size_bytes), (ArtifactState::Complete as i32, 5));
        let gaps = host
            .execution("execution")?
            .evidence
            .iter()
            .filter(|evidence| evidence.kind == "capture:gap")
            .map(|evidence| CaptureGap::decode(evidence.payload.as_slice()))
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            gaps,
            vec![CaptureGap {
                path: "capture/console.log".into(),
                offset: closed[0].size_bytes,
                reason: CaptureGapReason::Interrupted as i32,
            }]
        );
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}
