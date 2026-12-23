/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Captures and Follows Read Host Files Into Executions and Observers

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, atomic::AtomicU32};
use std::time::{Duration, SystemTime};
use std::{error::Error, num::NonZeroUsize};

// Third Party Imports
use harmos_protocol::host::PluginEntry;
use harmos_protocol::model::Source;
use prost::Message;
use prost_types::Timestamp;
use tokio::sync::Notify;

// Local Imports
use crate::{CaptureSettings, ControlledClock, Host, HostSettings, PlacementSettings, services};
use dokime::plugin::State;
use dokime::templates::{Context as StepContext, Step, Template};
use dokime::{Plugin, Suite};
use dokime_operations::host::content::artifacts;
use dokime_operations::host::files::{self, captures, follows};
use dokime_operations::host::{ClientSettings, Context};
use dokime_operations::{Clock, Error as HostError, Resources};
use dokime_protocol::host::FilesGetRequest;
use dokime_protocol::host::content::{ArtifactsGetRequest, ArtifactsListRequest};
use dokime_protocol::host::files::{
    CapturesCopyRequest, CapturesMirrorRequest, CapturesStopRequest, CapturesStreamRequest, FollowedChunk, FollowsCloseRequest,
    FollowsOpenRequest, FollowsReadRequest,
};
use dokime_protocol::model::{ArtifactMetadata, ArtifactScope, ArtifactState, CaptureGap, CaptureGapReason, Origin, PluginRun, origin};
use dokime_storage::{Execution, ExecutionState, storage_defaults};
use dokime_test_support::credentials;

/* === Constants === */

/// Live Passes Run Often Enough That Each Story Waits Only on What It Observes.
const INTERVAL_MS: u32 = 10;

/* === Macros === */

/* === Type Aliases === */

type Proof<T = ()> = Result<T, Box<dyn Error>>;

/* === Structs === */

struct FixedClock;

/// Lets the Test Start a Capture While the Execution's Only Step Is Running.
#[derive(Default)]
struct Gate {
    running: Notify,
    released: Notify,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Clock for FixedClock {
    fn now_ns(&self) -> i64 {
        1_000_000_000
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn settings() -> HostSettings {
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

fn operations() -> ClientSettings {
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

// An Admitted Execution and a Context Calling as Its Plugin.
fn execution(host: &Host, identifier: &str) -> Proof<Context> {
    host.store.create(&Execution {
        identifier: identifier.into(),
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
    Ok(caller(host, identifier))
}

fn caller(host: &Host, execution: &str) -> Context {
    let context = host.assembly.as_ref().unwrap().context.clone();
    let mut caller = context.as_ref().clone();
    caller.caller = Some(Resources {
        plugin: Arc::new(PluginEntry {
            name: "plugin".into(),
            ..Default::default()
        }),
        context,
        store: host.store.clone(),
        execution: execution.into(),
        capturing_executions: Vec::new(),
        step: String::new(),
        operation: "plugin.capture".into(),
        attempt: Arc::new(AtomicU32::new(1)),
        clock: Arc::new(FixedClock),
        prompts: host.prompts.clone(),
        written: Default::default(),
    });
    caller
}

fn logs(directory: &Path) -> Option<Source> {
    Some(Source {
        include: vec!["*.log".into()],
        ..Source::host(directory.to_string_lossy())
    })
}

// Writes Beside the Target, Then Renames Over It, So a Live Pass Never Sees a Partial File.
fn replace(path: &Path, data: &[u8], modified: SystemTime) -> Proof {
    let staged = path.with_extension("staged");
    let mut file = File::create(&staged)?;
    file.write_all(data)?;
    file.set_modified(modified)?;
    drop(file);
    fs::rename(staged, path)?;
    Ok(())
}

fn append(path: &Path, data: &[u8]) -> Proof {
    OpenOptions::new().append(true).open(path)?.write_all(data)?;
    Ok(())
}

async fn listed(context: &Context, execution: &str) -> Proof<Vec<ArtifactMetadata>> {
    let request = ArtifactsListRequest {
        scope: Some(ArtifactScope {
            execution_id: Some(execution.into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut artifacts = artifacts::list::handle(context, request).await?.artifacts;
    // The Controlled Clock Stands Still, So Artifacts of One Name Order by Size; Results Prove Creation Order.
    artifacts.sort_by_key(|artifact| (artifact.filename.clone(), artifact.size_bytes));
    Ok(artifacts)
}

// Lists on Each Host Change Until the Execution's Artifacts Satisfy `done`; Appends Raise None, So Each Capture Interval
// Lists Too.
async fn listed_until(context: &Context, execution: &str, done: impl Fn(&[ArtifactMetadata]) -> bool) -> Proof<Vec<ArtifactMetadata>> {
    let mut changes = context.host.changes();
    loop {
        changes.borrow_and_update();
        let artifacts = listed(context, execution).await?;
        if done(&artifacts) {
            return Ok(artifacts);
        }
        tokio::select! {
            changed = changes.changed() => changed?,
            () = tokio::time::sleep(Duration::from_millis(INTERVAL_MS.into())) => {}
        }
    }
}

fn shape(artifacts: &[ArtifactMetadata]) -> Vec<(&str, u64, ArtifactState)> {
    artifacts.iter().map(|artifact| (artifact.filename.as_str(), artifact.size_bytes, artifact.state())).collect()
}

fn gap(path: &str, offset: u64, reason: CaptureGapReason) -> CaptureGap {
    CaptureGap {
        path: path.into(),
        offset,
        reason: reason as i32,
    }
}

fn sorted(mut gaps: Vec<CaptureGap>) -> Vec<CaptureGap> {
    gaps.sort_by(|left, right| (&left.path, left.offset).cmp(&(&right.path, right.offset)));
    gaps
}

fn recorded_gaps(host: &Host, execution: &str) -> Proof<Vec<CaptureGap>> {
    let evidence = host.execution(execution)?.evidence;
    let gaps =
        evidence.iter().filter(|evidence| evidence.kind == "capture:gap").map(|evidence| CaptureGap::decode(evidence.payload.as_slice()));
    Ok(sorted(gaps.collect::<Result<Vec<_>, _>>()?))
}

fn chunk(path: &str, data: &[u8], change: Option<CaptureGapReason>) -> FollowedChunk {
    FollowedChunk {
        path: path.into(),
        data: data.to_vec(),
        change: change.map(|change| change as i32),
    }
}

async fn hold(context: &StepContext) -> dokime::Result<()> {
    let gate = context.plugin::<Arc<Gate>>()?;
    gate.running.notify_one();
    gate.released.notified().await;
    Ok(())
}

/* === Tests === */

#[test]
fn a_stream_appends_new_bytes_across_truncation_replacement_and_new_files() -> Proof {
    credentials::run(Box::pin(async {
        // Stream Every Log of a Device Folder; Existing Logs Start at Their Current End
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let path = |name: &str| device.path().join(name);
        fs::write(path("append.log"), b"old\n")?;
        fs::write(path("truncate.log"), b"0123456789")?;
        fs::write(path("replace.log"), b"before\n")?;
        fs::write(path("vanish.log"), b"gone\n")?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        let context = execution(&host, "execution")?;
        let request = CapturesStreamRequest {
            source: logs(device.path()),
            output: "device".into(),
            interval_ms: INTERVAL_MS,
        };
        let capture = captures::stream::handle(&context, request).await?.capture_id;

        // A Live Pass Appends New Bytes, and the Listing Shows the Growing Size
        append(&path("append.log"), b"new\n")?;
        let growing =
            listed_until(&context, "execution", |artifacts| artifacts.first().is_some_and(|artifact| artifact.size_bytes == 4)).await?;
        assert_eq!(shape(&growing), vec![("device/append.log", 4, ArtifactState::Growing)]);

        // Truncate, Replace, Remove and Add Logs While the Stream Runs
        File::options().write(true).open(path("truncate.log"))?.set_len(4)?;
        replace(&path("replace.log"), b"after the replacement\n", SystemTime::now())?;
        fs::remove_file(path("vanish.log"))?;
        replace(&path("late.log"), b"late\n", SystemTime::now())?;

        // Stopping Takes a Final Pass and Closes One Artifact per Log
        let stopped = captures::stop::handle(&context, CapturesStopRequest { capture_id: capture }).await?;
        let closed = listed(&context, "execution").await?;
        assert_eq!(
            shape(&closed),
            vec![
                ("device/append.log", 4, ArtifactState::Complete),
                ("device/late.log", 5, ArtifactState::Complete),
                ("device/replace.log", 22, ArtifactState::Complete),
                ("device/truncate.log", 4, ArtifactState::Complete),
            ]
        );
        assert_eq!(stopped.artifacts.len(), 4);

        // Every Discontinuity Is a Gap in the Result and in the Execution's Evidence
        let expected = vec![
            gap("device/replace.log", 7, CaptureGapReason::Replaced),
            gap("device/truncate.log", 10, CaptureGapReason::Truncated),
            gap("device/vanish.log", 5, CaptureGapReason::Vanished),
        ];
        assert_eq!(sorted(stopped.gaps.clone()), expected);
        assert_eq!(recorded_gaps(&host, "execution")?, expected);

        // A Second Stop Replays the Same Result
        assert_eq!(captures::stop::handle(&context, CapturesStopRequest { capture_id: capture }).await?, stopped);
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_stream_closes_a_vanished_log_without_waiting_for_the_stop_and_continues_it_when_it_returns() -> Proof {
    credentials::run(Box::pin(async {
        // Stream a Log That Grows, Then Rotates Away
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let path = device.path().join("rotated.log");
        fs::write(&path, b"")?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        let context = execution(&host, "execution")?;
        let request = CapturesStreamRequest {
            source: logs(device.path()),
            output: "device".into(),
            interval_ms: INTERVAL_MS,
        };
        let capture = captures::stream::handle(&context, request).await?.capture_id;
        append(&path, b"line\n")?;
        listed_until(&context, "execution", |artifacts| artifacts.first().is_some_and(|artifact| artifact.size_bytes == 5)).await?;

        // The Next Pass Records the Gap and Completes Its Artifact While the Stream Keeps Running
        fs::remove_file(&path)?;
        let closed = listed_until(&context, "execution", |artifacts| {
            artifacts.first().is_some_and(|artifact| artifact.state() == ArtifactState::Complete)
        })
        .await?;
        assert_eq!(shape(&closed), vec![("device/rotated.log", 5, ArtifactState::Complete)]);

        // The Log Written Again Continues the Same Artifact After the Gap
        fs::write(&path, b"again\n")?;
        listed_until(&context, "execution", |artifacts| artifacts.first().is_some_and(|artifact| artifact.size_bytes == 11)).await?;
        let stopped = captures::stop::handle(&context, CapturesStopRequest { capture_id: capture }).await?;
        assert_eq!(shape(&listed(&context, "execution").await?), vec![("device/rotated.log", 11, ArtifactState::Complete)]);
        assert_eq!(stopped.artifacts.len(), 1);
        assert_eq!(stopped.gaps, vec![gap("device/rotated.log", 5, CaptureGapReason::Vanished)]);
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_stream_closes_a_quiet_log_once_a_newer_one_grows_and_continues_it_on_new_bytes() -> Proof {
    credentials::run_paused(Box::pin(async {
        // Stream a Device Log, Then Rotate to a Newer One
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let path = |name: &str| device.path().join(name);
        fs::write(path("first.log"), b"")?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        let context = execution(&host, "execution")?;
        let request = CapturesStreamRequest {
            source: logs(device.path()),
            output: "device".into(),
            interval_ms: INTERVAL_MS,
        };
        let capture = captures::stream::handle(&context, request).await?.capture_id;
        append(&path("first.log"), b"rotate\n")?;
        replace(&path("second.log"), b"second\n", SystemTime::now() + Duration::from_secs(60))?;
        listed_until(&context, "execution", |artifacts| artifacts.len() == 2 && artifacts.iter().all(|artifact| artifact.size_bytes == 7))
            .await?;

        // Once Quiet a While, the Rotated Log Closes While the Newest Keeps Growing
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(60)).await;
        tokio::time::resume();
        let rotated = listed_until(&context, "execution", |artifacts| {
            artifacts.first().is_some_and(|artifact| artifact.state() == ArtifactState::Complete)
        })
        .await?;
        assert_eq!(
            shape(&rotated),
            vec![("device/first.log", 7, ArtifactState::Complete), ("device/second.log", 7, ArtifactState::Growing)]
        );

        // New Bytes in the Rotated Log Continue Its One Artifact From Its Cursor
        append(&path("first.log"), b"late\n")?;
        listed_until(&context, "execution", |artifacts| artifacts.first().is_some_and(|artifact| artifact.size_bytes == 12)).await?;
        let stopped = captures::stop::handle(&context, CapturesStopRequest { capture_id: capture }).await?;
        assert_eq!(
            shape(&listed(&context, "execution").await?),
            vec![("device/first.log", 12, ArtifactState::Complete), ("device/second.log", 7, ArtifactState::Complete)]
        );
        assert!(stopped.gaps.is_empty());
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_stream_past_the_file_limit_keeps_following_the_newest_logs() -> Proof {
    credentials::run(Box::pin(async {
        // Three Rotated Logs Already Exceed a Two-File Limit
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let start = SystemTime::now() - Duration::from_secs(60);
        for (index, name) in ["a.log", "b.log", "c.log"].into_iter().enumerate() {
            replace(&device.path().join(name), b"", start + Duration::from_secs(index as u64))?;
        }
        let mut limited = settings();
        limited.capture.maximum_files = 2;
        let host = Host::open(root.path(), limited, operations()).await?;
        let context = execution(&host, "execution")?;
        let request = CapturesStreamRequest {
            source: logs(device.path()),
            output: "device".into(),
            interval_ms: INTERVAL_MS,
        };
        let capture = captures::stream::handle(&context, request).await?.capture_id;

        // The Newest Log and Then a Newly Rotated One Are Captured While Older Logs Leave the Selection
        append(&device.path().join("c.log"), b"c1\n")?;
        listed_until(&context, "execution", |artifacts| artifacts.iter().any(|artifact| artifact.size_bytes == 3)).await?;
        fs::write(device.path().join("d.log"), b"d1\n")?;
        let captured = listed_until(&context, "execution", |artifacts| {
            artifacts.len() == 2 && artifacts.iter().all(|artifact| artifact.size_bytes == 3)
        })
        .await?;
        assert_eq!(shape(&captured).into_iter().map(|(name, ..)| name).collect::<Vec<_>>(), vec!["device/c.log", "device/d.log"]);
        let stopped = captures::stop::handle(&context, CapturesStopRequest { capture_id: capture }).await?;
        assert_eq!((stopped.artifacts.len(), stopped.gaps), (2, Vec::new()));
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_mirror_keeps_one_artifact_per_file_holding_its_latest_version() -> Proof {
    credentials::run(Box::pin(async {
        // Mirror the Newest Log; Its Current Version Is Copied Before the Call Returns
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let start = SystemTime::now() - Duration::from_secs(60);
        replace(&device.path().join("first.log"), b"v1\n", start)?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        let context = execution(&host, "execution")?;
        let request = CapturesMirrorRequest {
            source: logs(device.path()).map(|source| Source { newest: true, ..source }),
            output: "mirror".into(),
            interval_ms: INTERVAL_MS,
        };
        let capture = captures::mirror::handle(&context, request).await?.capture_id;
        let first = listed(&context, "execution").await?;
        assert_eq!(shape(&first), vec![("mirror/first.log", 3, ArtifactState::Complete)]);
        let name = first[0].artifact_id.clone();
        let replaced = artifacts::get::handle(&context, ArtifactsGetRequest { name: name.clone(), at: None }).await?.file;

        // A Log Rewritten Twice Keeps Its One Artifact, Which Holds the Last Version; the Replaced Bytes Are Released
        replace(&device.path().join("first.log"), b"version 2\n", start + Duration::from_secs(1))?;
        listed_until(&context, "execution", |artifacts| artifacts[0].size_bytes == 10).await?;
        replace(&device.path().join("first.log"), b"third version\n", start + Duration::from_secs(2))?;
        let latest = listed_until(&context, "execution", |artifacts| artifacts[0].size_bytes == 14).await?;
        assert_eq!(shape(&latest), vec![("mirror/first.log", 14, ArtifactState::Complete)]);
        assert_eq!(latest[0].artifact_id, name);
        assert!(replaced.is_some());
        assert!(files::get::handle(&context, FilesGetRequest { file: replaced, at: None }).await.is_err());

        // A Newer Log Takes Over the Selection; the Older One Keeps Its Last Version
        replace(&device.path().join("second.log"), b"second\n", start + Duration::from_secs(3))?;
        let stopped = captures::stop::handle(&context, CapturesStopRequest { capture_id: capture }).await?;
        assert_eq!(
            shape(&listed(&context, "execution").await?),
            vec![("mirror/first.log", 14, ArtifactState::Complete), ("mirror/second.log", 7, ArtifactState::Complete)]
        );
        let reported = stopped.artifacts.iter().map(|artifact| (artifact.artifact.as_str(), artifact.size_bytes)).collect::<Vec<_>>();
        assert_eq!(reported, vec![("mirror/first.log", 14), ("mirror/second.log", 7)]);
        assert!(stopped.gaps.is_empty());
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_copy_takes_each_selected_file_once() -> Proof {
    credentials::run(Box::pin(async {
        // Copy Every Text File Below a Folder; an Excluded One Is Never Listed or Read, Though an Include Matches It
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        fs::create_dir(device.path().join("nested"))?;
        fs::write(device.path().join("alpha.txt"), b"alpha")?;
        fs::write(device.path().join("nested/beta.txt"), b"beta")?;
        fs::write(device.path().join("nested/secret.txt"), b"secret")?;
        fs::write(device.path().join("skipped.bin"), b"binary")?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        let context = execution(&host, "execution")?;
        let tree = Source {
            include: vec!["**/*.txt".into()],
            exclude: vec!["**/secret.txt".into()],
            ..Source::host(device.path().to_string_lossy())
        };
        let copied = captures::copy::handle(
            &context,
            CapturesCopyRequest {
                source: Some(tree),
                output: "copied".into(),
            },
        )
        .await?;
        let reported = copied.artifacts.iter().map(|artifact| (artifact.artifact.as_str(), artifact.size_bytes)).collect::<Vec<_>>();
        assert_eq!(reported, vec![("copied/alpha.txt", 5), ("copied/nested/beta.txt", 4)]);
        assert!(copied.gaps.is_empty());

        // A Single File Takes the Output as Its Name; a Missing One Is Refused
        let single = |name: &str| Some(Source::host(device.path().join(name).to_string_lossy()));
        let request = CapturesCopyRequest {
            source: single("alpha.txt"),
            output: "single.txt".into(),
        };
        captures::copy::handle(&context, request).await?;
        let missing = CapturesCopyRequest {
            source: single("missing.txt"),
            output: "missing.txt".into(),
        };
        assert!(matches!(captures::copy::handle(&context, missing).await, Err(HostError::NotFound(_))));

        // An Exclude Without an Include Is Refused Before Anything Is Listed
        let unanchored = CapturesCopyRequest {
            source: Some(Source {
                exclude: vec!["**/secret.txt".into()],
                ..Source::host(device.path().to_string_lossy())
            }),
            output: "refused".into(),
        };
        let refused = captures::copy::handle(&context, unanchored).await;
        assert!(matches!(refused, Err(HostError::Invalid(message)) if message.contains("Add an Include Glob")));
        assert_eq!(
            shape(&listed(&context, "execution").await?),
            vec![
                ("copied/alpha.txt", 5, ArtifactState::Complete),
                ("copied/nested/beta.txt", 4, ArtifactState::Complete),
                ("single.txt", 5, ArtifactState::Complete),
            ]
        );
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn a_follow_reads_bytes_written_after_it_opened() -> Proof {
    credentials::run(Box::pin(async {
        // Open a Follow Owned by the Plugin; Existing Bytes Are Not Read
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let path = |name: &str| device.path().join(name);
        fs::write(path("device.log"), b"boot\n")?;
        let host = Host::open(root.path(), settings(), operations()).await?;
        let context = host.assembly.as_ref().unwrap().context.as_ref().clone();
        let opened = follows::open::handle(&context, "plugin", FollowsOpenRequest { source: logs(device.path()) }).await?;
        let read = |plugin: &'static str| follows::read::handle(&context, plugin, FollowsReadRequest { follow_id: opened.follow_id });
        assert!(read("plugin").await?.chunks.is_empty());

        // Appended Lines and New Files Arrive Once
        append(&path("device.log"), b"ready\n")?;
        fs::write(path("late.log"), b"late\n")?;
        assert_eq!(read("plugin").await?.chunks, vec![chunk("device.log", b"ready\n", None), chunk("late.log", b"late\n", None)]);
        assert!(read("plugin").await?.chunks.is_empty());

        // A Truncated File Restarts at Offset 0 and Says So
        fs::write(path("device.log"), b"x\n")?;
        assert_eq!(read("plugin").await?.chunks, vec![chunk("device.log", b"x\n", Some(CaptureGapReason::Truncated))]);

        // Only the Opening Plugin Reads It, Until It Closes
        assert!(matches!(read("other").await, Err(HostError::NotFound(_))));
        follows::close::handle(&context, "plugin", FollowsCloseRequest { follow_id: opened.follow_id }).await?;
        assert!(matches!(read("plugin").await, Err(HostError::NotFound(_))));

        // A Stopped Plugin's Follows Are Forgotten
        let reopened = follows::open::handle(&context, "plugin", FollowsOpenRequest { source: logs(device.path()) }).await?;
        context.follows.forget("plugin");
        let forgotten = follows::read::handle(&context, "plugin", FollowsReadRequest { follow_id: reopened.follow_id }).await;
        assert!(matches!(forgotten, Err(HostError::NotFound(_))));
        drop(context);
        host.shutdown().await?;
        Ok(())
    }))
}

#[test]
fn sealing_stops_a_running_stream_after_its_final_pass() -> Proof {
    credentials::run(Box::pin(async {
        // Run a Plugin Step That Holds Its Execution Open
        let root = credentials::tempdir()?;
        let device = credentials::tempdir()?;
        let log = device.path().join("console.log");
        fs::write(&log, b"before\n")?;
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
            identifier: "capture_fixture".into(),
            state: State::new(gate.clone()),
            suites: vec![Suite {
                identifier: "capture_fixture.suite".into(),
                label: "Capture".into(),
                templates: vec![template],
                ..Suite::of::<()>()
            }],
            ..Plugin::of::<()>("1.0.0")
        };
        let registered = client.plugins().register(plugin).await?;
        let host = &server.host;
        let cases = client.cases().create::<()>([()]).await?;
        let cycle = client.cycle("Capture").await?;
        let execution = cycle.execution(&cases[0]).await?.identifier().to_owned();
        let run = host.start_execution(&execution, "").await?;
        gate.running.notified().await;

        // Start a Stream Nothing Stops, Then Write to the Log
        let context = caller(host, &execution);
        let request = CapturesStreamRequest {
            source: Some(Source::host(log.to_string_lossy())),
            output: "console.log".into(),
            interval_ms: u32::MAX,
        };
        captures::stream::handle(&context, request).await?;
        append(&log, b"during\n")?;
        drop(context);
        gate.released.notify_one();

        // Sealing Takes the Final Pass, So the Artifact Holds Every New Byte
        let result = run.wait().await?;
        assert_eq!(result.executions[0].state, ExecutionState::Sealed);
        let context = host.assembly.as_ref().unwrap().context.as_ref().clone();
        assert_eq!(shape(&listed(&context, &execution).await?), vec![("console.log", 7, ArtifactState::Complete)]);
        drop(context);
        registered.unregister().await?;
        client.close().await?;
        server.close().await?;
        Ok(())
    }))
}
