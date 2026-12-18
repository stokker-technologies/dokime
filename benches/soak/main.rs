/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Soak a Real Host and the OBC Plugin's Soak Run for Hours, Syncing Through the Fabric Plugin, Sampling Footprints and Read Latency,
// Then Time the Stop, Seal, Sync and Restart
//
// cargo run --profile bench -p dokime-benches --bin soak -- --duration 4h
//
// While it runs, every plot stays watched and the sidebar is read as the desktop does. The run fails, in summary.json and its exit
// code, on lost samples, lost log bytes, an execution failure, a sidebar timeout or reads that slow with run age. --quick is the
// early warning: 20 minutes with 5 s log rotation, meant for a debug build.
//
// Writes samples.csv as it runs, then summary.json and report.html, under target/soak/<start> unless --output is given.

/* === Modules === */

mod load;
mod probe;
mod report;
mod sync;
mod verdict;

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::collections::HashMap;
use std::env::{self, consts::EXE_SUFFIX};
use std::error::Error;
use std::fs::{self, File};
use std::future::Future;
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// Third Party Imports
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::time;
use tonic::transport::{Channel, Endpoint};

// Local Imports
use dokime::{CapturedRecordSelection, EvidenceScope, Value};
use dokime_client_internal::{
    Client, ClientSettings, DocumentScope, EvidenceRecordsListOptions, EvidenceStatisticsOptions, ExecutionState, PluginsWatchOptions,
    RegisteredSelection, RegisteredSelectionParametersEntry, ReportState, ReportSubject, ReportsCreateOptions, SelectionPlan,
    SelectionValues, StatusLogsListOptions, execution_outcome,
};
use dokime_operations::host::documents::plot;
use dokime_protocol::host::plots::snapshots_client::SnapshotsClient;
use dokime_protocol::host::plots::{PlotRequest, SnapshotsListRequest};
use dokime_protocol::host::report_subject;
use dokime_protocol::model::card::Body;
use dokime_protocol::model::{Termination, origin, value};
use dokime_runtime::{CredentialNamespace, INTERVAL_LAG, INTERVAL_WINDOW, PLUGIN_LOAD, PlacementSettings, PluginProcess, process};
use dokime_test_support::credentials::CredentialStore;
use harmos_protocol::host::PluginState;
use harmos_protocol::host::{PluginPlacement, PluginRemote, PluginValue};
use harmos_protocol::model::{PageRequest, StorageTransferSettings};
use load::Recorder;
use plugin_obc::suites::soak;
use probe::Footprint;

/* === Constants === */

/// The Desktop's Live Plot Window and Point Budget.
const WINDOW_S: f64 = 300.0;
const POINTS: u64 = 2000;
/// The Desktop's Client Read Timeout, `read_timeout` in crates/dokime-gui/src-tauri/src/connection/host.rs `desktop_settings`.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// The Soak Plugin's Declared Rates: Each Telemetry Channel Every 1 ms, Distance Every 100 ms.
const TELEMETRY_HZ: f64 = 1000.0;
const DISTANCE_HZ: f64 = 10.0;
/// The Local Fabric Stand-In Every Soak Syncs To Unless Told Otherwise.
const FABRIC: &str = "http://localhost:7443";
/// The Longest a Sealed Execution May Take to Reach the Shared Store.
const SYNC_GUARD: Duration = Duration::from_secs(600);
/// The Longest a Stopped Execution May Take to Seal, and Then to Freeze Its Report Before the Driver Asks for It.
const SEAL_GUARD: Duration = Duration::from_secs(1800);
const POLL: Duration = Duration::from_millis(250);

/* === Macros === */

/* === Type Aliases === */

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/* === Structs === */

struct Options {
    duration: Duration,
    interval: Duration,
    rotate_s: f64,
    freeze_wait: Duration,
    output: PathBuf,
    host: PathBuf,
    plugin: PathBuf,
    /// The Fabric Endpoint to Sync Through; None Turns Sync Off.
    fabric: Option<String>,
    fabric_plugin: PathBuf,
}

struct Host {
    child: Child,
    url: String,
}

/// One Probe: Footprints, Storage and the Latency of the Reads a Live Execution Page Repeats.
struct Sample {
    elapsed_s: f64,
    host: Footprint,
    plugin: Footprint,
    fabric: Footprint,
    storage_bytes: u64,
    storage_files: u64,
    database_bytes: u64,
    wal_bytes: u64,
    retained_views: u64,
    device_files: u64,
    telemetry_rows: u64,
    distance_rows: u64,
    connection_records: u64,
    log_matches: u64,
    health_events: u64,
    refresh_live_ms: f64,
    refresh_all_ms: f64,
    /// Whole-Run Refresh of Each Plot Alone, in Document Order.
    plots: Vec<f64>,
    statistics_distance_ms: f64,
    statistics_telemetry_ms: f64,
    records_ms: f64,
    execution_ms: f64,
    /// Every Page of the Execution's Document, as the Desktop Reads It on Each Refresh.
    document_ms: f64,
    document_frames: u64,
    steps_ms: f64,
    /// Executions This Host Shared and Imported Since It Started, and Whether the Latest Sync Round Failed.
    sync_pushed: u64,
    sync_pulled: u64,
    sync_failed: bool,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Options {
    fn parse() -> Result<Self> {
        let started = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let binaries = env::current_exe()?.parent().ok_or("Locate Binaries: Run the Soak From Its Target Directory")?.to_owned();
        let mut options = Self {
            duration: Duration::from_secs(4 * 3600),
            interval: Duration::from_secs(30),
            rotate_s: 0.0,
            freeze_wait: Duration::from_secs(600),
            output: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("../target/soak/{started}-{}", std::process::id())),
            host: binaries.join(format!("dokime-host{EXE_SUFFIX}")),
            plugin: binaries.join(format!("plugin-obc{EXE_SUFFIX}")),
            fabric: Some(FABRIC.into()),
            fabric_plugin: binaries.join(format!("plugin-fabric{EXE_SUFFIX}")),
        };
        // --quick Sets Early-Warning Defaults That Explicit Flags Still Override.
        if env::args().any(|argument| argument == "--quick") {
            options.duration = Duration::from_secs(20 * 60);
        }
        let mut arguments = env::args().skip(1);
        while let Some(argument) = arguments.next() {
            let mut value = || arguments.next().ok_or_else(|| format!("Soak: Supply a Value for {argument}"));
            match argument.as_str() {
                "--duration" => options.duration = positive(&argument, &value()?)?,
                "--interval" => options.interval = positive(&argument, &value()?)?,
                "--rotate" => options.rotate_s = duration(&argument, &value()?)?.as_secs_f64(),
                "--freeze-wait" => options.freeze_wait = duration(&argument, &value()?)?,
                "--output" => options.output = PathBuf::from(value()?),
                "--host" => options.host = PathBuf::from(value()?),
                "--plugin" => options.plugin = PathBuf::from(value()?),
                "--fabric" => options.fabric = Some(value()?),
                "--fabric-plugin" => options.fabric_plugin = PathBuf::from(value()?),
                "--no-sync" => options.fabric = None,
                "--quick" => {}
                _ => return Err(format!("Soak: Unknown Argument {argument}").into()),
            }
        }
        let fabric = options.fabric.as_ref().map(|_| &options.fabric_plugin);
        for binary in [&options.host, &options.plugin].into_iter().chain(fabric) {
            if !binary.is_file() {
                return Err(format!("Soak: Build It First: {}", binary.display()).into());
            }
        }
        Ok(options)
    }
}

impl Host {
    async fn start(
        executable: &Path, root: &Path, namespace: &CredentialNamespace, environment: &[(&str, std::ffi::OsString)], log: &Path,
    ) -> Result<Self> {
        // Every Start Appends to One Log, So the Run and Its Restart Read as One Timeline Beside the Samples.
        let log = File::options().create(true).append(true).open(log)?;
        let mut child = Command::from(process::command(executable))
            .envs(environment.iter().cloned())
            .args(["--credential-namespace", namespace.as_str(), "--endpoint", "127.0.0.1:0", "--storage"])
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log))
            .kill_on_drop(true)
            .spawn()?;
        let mut lines = BufReader::new(child.stdout.take().ok_or("Start Host: Missing Standard Output")?).lines();
        let url = lines.next_line().await?.ok_or("Start Host: Exited Before Announcing Its Listener")?;
        Ok(Self { child, url })
    }

    fn pid(&self) -> u32 {
        self.child.id().unwrap_or_default()
    }

    /// Closing Standard Input Asks the Host to Close Its Server and Exit.
    async fn close(mut self) -> Result<()> {
        drop(self.child.stdin.take());
        let status = self.child.wait().await?;
        if !status.success() {
            return Err(format!("Close Host: Exited With {status}").into());
        }
        Ok(())
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let options = Options::parse()?;
    let passed = tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(soak(options))?;
    if !passed {
        std::process::exit(1);
    }
    Ok(())
}

/// Soak, Report and Say Whether the Run Passed.
async fn soak(options: Options) -> Result<bool> {
    let storage = options.output.join("storage");
    let device = soak::logs();
    claim(&options.output)?;
    fs::create_dir(&storage)?;
    let output = fs::canonicalize(&options.output)?;
    println!("Soak | {} for {:?}, Sampling Every {:?}", output.display(), options.duration, options.interval);
    let credentials = CredentialStore::start(&output).await?;
    let namespace = CredentialNamespace::new(format!("dokime-soak-{}", std::process::id()))?;
    let placement = placement();

    // Serve the OBC Plugin and Admit It to a Real Host Process
    let mut plugin = PluginProcess::start(&options.plugin, true, &placement).await?;
    let host = Host::start(&options.host, &storage, &namespace, &credentials.environment, &output.join("host.log")).await?;
    let channel = Endpoint::from_shared(host.url.clone())?.connect().await?;
    let client = Client::from_channel(channel.clone(), client_settings(&placement))?;
    let entry = client
        .plugins
        .create(
            plugin_obc::IDENTIFIER,
            PluginPlacement {
                kind: Some(plugin_placement(plugin.endpoint())),
            },
            PluginValue { enabled: true },
        )
        .await?
        .entry
        .ok_or("Admit Plugin: Return Its Entry")?;
    ready(&client, entry).await?;
    let run = output.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| std::process::id().to_string());
    let store = options.fabric.as_deref().map(|endpoint| sync::store(endpoint, &run)).unwrap_or_default();
    let fabric = match &options.fabric {
        Some(endpoint) => Some(sync::start(&client, &placement, &options.fabric_plugin, endpoint, &store).await?),
        None => None,
    };
    let (cycle, execution, streams) = admit(&client, &options).await?;
    let scope = DocumentScope {
        cycle_id: cycle,
        execution_id: execution.clone(),
    };
    let live = requests(&execution, &soak::document().into(), Some(WINDOW_S));
    let all = requests(&execution, &soak::document().into(), None);
    let telemetry = soak::channels().swap_remove(0);
    let distance = soak::DISTANCE;
    println!("Soak | Execution {execution} | Streams {streams:?}");

    // Probe Until the Duration Passes, Writing Each Row Before the Next So a Cut-Short Run Still Reports
    let mut csv = File::create(output.join("samples.csv"))?;
    let plot_ids = all.iter().map(|request| request.plot_id.clone().unwrap_or_default()).collect::<Vec<_>>();
    let columns = report::columns(&plot_ids);
    writeln!(csv, "{}", columns.join(","))?;
    let mut samples = Vec::new();
    let mut ended_early = None;
    let started = Instant::now();
    let mut snapshots = SnapshotsClient::new(channel.clone()).max_decoding_message_size(placement.message_bytes.get());
    // The Desktop's Live Page Reads Beside the Probes for the Whole Run, Until the Execution Seals
    let recorder = Recorder::new(started);
    let load = load::start(&client, &snapshots, &scope, &live, &recorder);
    loop {
        let (storage_bytes, storage_files) = probe::tree(&storage);
        let sample = Sample {
            elapsed_s: started.elapsed().as_secs_f64(),
            host: probe::footprint(host.pid()).unwrap_or_default(),
            plugin: probe::footprint(plugin.id()).unwrap_or_default(),
            fabric: fabric.as_ref().and_then(|fabric| probe::footprint(fabric.id())).unwrap_or_default(),
            storage_bytes,
            storage_files,
            database_bytes: probe::size(&storage.join("storage.sqlite3")),
            wal_bytes: probe::size(&storage.join("storage.sqlite3-wal")),
            retained_views: probe::views(&storage),
            device_files: probe::tree(&device).1,
            ..read(&client, &mut snapshots, &scope, &live, &all, &telemetry, distance).await?
        };
        let row = report::row(&sample);
        writeln!(csv, "{}", row.iter().map(|value| format!("{value}")).collect::<Vec<_>>().join(","))?;
        csv.flush()?;
        println!(
            "Soak | {:>6.0} s | host {:.0} MB | plugin {:.0} MB | storage {:.0} MB | refresh {:.0}/{:.0} ms | telemetry {} rows",
            sample.elapsed_s,
            sample.host.private as f64 / 1e6,
            sample.plugin.private as f64 / 1e6,
            sample.storage_bytes as f64 / 1e6,
            sample.refresh_live_ms,
            sample.refresh_all_ms,
            sample.telemetry_rows
        );
        samples.push(sample);
        // A Run That Ended on Its Own (a Failed Step) Is Finalized at Once, So Its Summary Says Why
        if let Some(state) = ended(&client, &execution).await {
            println!("Soak | {:>6.0} s | The Execution Ended Before Stop (State {state})", started.elapsed().as_secs_f64());
            recorder.fail("Execution Failure", format!("The Execution Ended Before Stop (State {state})"));
            ended_early = Some(state);
            break;
        }
        // Sample on the Interval Grid, Skipping Slots a Slow Read Overran, and End on Elapsed Time
        let elapsed = started.elapsed();
        if elapsed >= options.duration {
            break;
        }
        let next = options.interval.mul_f64((elapsed.as_secs_f64() / options.interval.as_secs_f64()).floor() + 1.0);
        time::sleep(next.min(options.duration).saturating_sub(elapsed)).await;
    }

    // Stop as an Operator Would, Then Time Each Phase Until the Report Is Frozen
    let run_s = started.elapsed().as_secs_f64();
    let stopping = Instant::now();
    let stop_s = match ended_early {
        Some(_) => None,
        None => {
            println!("Soak | Stopping {execution}");
            if let Err(error) = client.executions.stop(execution.clone()).await {
                recorder.fail("Execution Failure", format!("Stop: {error}"));
            }
            let stop_s = stopping.elapsed().as_secs_f64();
            println!("Soak | Stop Answered in {stop_s:.3} s");
            Some(stop_s)
        }
    };
    let mut last_detail = None;
    let (mut closed_s, mut sealed_s, mut report_s, mut last, mut poll_failures) = (None, None, None, (-1, -1), 0u64);
    // A Slow or Failed Poll Is Counted and Retried; Only the Seal Guard Ends Finalization Early
    loop {
        let read = time::timeout(READ_TIMEOUT, client.executions.get(execution.clone())).await;
        let read = read.map_err(|_| format!("Exceeded {READ_TIMEOUT:?}").into()).and_then(|read| read.map_err(Box::<dyn Error>::from));
        let detail = match read.map(|response| response.execution) {
            Ok(Some(detail)) => detail,
            failed => {
                poll_failures += 1;
                let reason = failed.err().map_or_else(|| "No Execution Returned".to_owned(), |error| error.to_string());
                println!("Soak | {:>8.3} s After Stop | Poll Failed: {reason}", stopping.elapsed().as_secs_f64());
                if stopping.elapsed() > SEAL_GUARD {
                    println!("Soak | The Execution Did Not Seal Within {SEAL_GUARD:?}");
                    recorder.fail("Execution Failure", format!("Not Sealed Within {SEAL_GUARD:?}"));
                    break;
                }
                time::sleep(POLL).await;
                continue;
            }
        };
        let state = detail.summary.as_ref().map(|summary| summary.state).unwrap_or_default();
        let report = detail.report.as_ref().map(|report| report.state).unwrap_or_default();
        last_detail = Some(detail);
        let at = Some(stopping.elapsed().as_secs_f64());
        if last != (state, report) {
            last = (state, report);
            println!("Soak | {:>8.3} s After Stop | Execution State {state} | Report State {report}", stopping.elapsed().as_secs_f64());
        }
        if state >= ExecutionState::Closed as i32 && closed_s.is_none() {
            closed_s = at;
        }
        if state == ExecutionState::Sealed as i32 && sealed_s.is_none() {
            sealed_s = at;
        }
        if report == ReportState::Ready as i32 {
            report_s = at;
            break;
        }
        match sealed_s {
            None if stopping.elapsed() > SEAL_GUARD => {
                println!("Soak | The Execution Did Not Seal Within {SEAL_GUARD:?}");
                recorder.fail("Execution Failure", format!("Not Sealed Within {SEAL_GUARD:?}"));
                break;
            }
            Some(sealed) if stopping.elapsed().as_secs_f64() - sealed > options.freeze_wait.as_secs_f64() => break,
            _ => {}
        }
        time::sleep(POLL).await;
    }
    // The Desktop Closes Its Page Once the Run Is Sealed
    drop(load);
    // The Sealed Execution Reaches the Shared Store on a Later Sync Round
    let mut shared_s = None;
    if fabric.is_some() && sealed_s.is_some() {
        let (mut seen, waiting) = (None, Instant::now());
        while waiting.elapsed() < SYNC_GUARD {
            let status = sync::status(&client).await.unwrap_or_default();
            if status.pushed > 0 {
                shared_s = Some(stopping.elapsed().as_secs_f64());
                break;
            }
            let state = (status.state, status.failure.clone());
            if seen.as_ref() != Some(&state) {
                println!(
                    "Soak | {:>8.3} s After Stop | Sync State {} {}",
                    stopping.elapsed().as_secs_f64(),
                    state.0,
                    state.1.as_deref().unwrap_or("")
                );
                seen = Some(state);
            }
            time::sleep(POLL).await;
        }
        match shared_s {
            Some(shared) => println!("Soak | Shared to the Fabric Store {shared:.3} s After Stop"),
            None => println!("Soak | The Sealed Execution Did Not Reach the Fabric Store Within {SYNC_GUARD:?}"),
        }
    }
    let synced = sync::status(&client).await.unwrap_or_default();
    // The Host Keeps Only Its Latest Events, So Save Those Around Stop and Seal Before Later Work Displaces Them
    let seal_logs = logs(&client).await.unwrap_or_else(|error| format!("Read Host Logs: {error}\n"));
    fs::write(output.join("host-logs-seal.txt"), seal_logs)?;
    // A Freeze That Never Lands Is Timed as Download Would Create It on Demand.
    let created = match report_s {
        Some(_) => None,
        None => {
            println!("Soak | No Frozen Report After {:?}; Creating It on Demand", options.freeze_wait);
            let subject = ReportSubject {
                kind: Some(report_subject::Kind::Execution(execution.clone())),
            };
            let options = ReportsCreateOptions {
                request_id: Some("soak-report".into()),
                ..Default::default()
            };
            let creating = Instant::now();
            Some(match client.reports.create_with(subject, String::new(), options).await {
                Ok(_) => json!({ "create_s": creating.elapsed().as_secs_f64() }),
                Err(error) => json!({ "error": error.to_string() }),
            })
        }
    };
    fs::write(output.join("host-logs.txt"), logs(&client).await.unwrap_or_else(|error| format!("Read Host Logs: {error}\n")))?;
    println!("Soak | Reading the Sealed Run");
    let sealed = read(&client, &mut snapshots, &scope, &live, &all, &telemetry, distance).await?;
    // Every Device Log's Stored Bytes Against Its Source File, Once Capture Has Settled
    let stored = load::timed(&recorder, "Artifacts/List", "Artifact Read", load::artifacts(&client, &execution)).await.unwrap_or_default();
    let artifacts = verdict::artifacts(&recorder, &device, &stored);
    // Stored Samples per Second Over the Execution's Own Span
    let span_s = last_detail
        .as_ref()
        .and_then(|detail| Some(seconds(detail.finished_at.as_ref()?) - seconds(detail.started_at.as_ref()?)))
        .filter(|span| *span > 0.0)
        .unwrap_or(run_s);
    let rates = json!({
        telemetry.as_str(): verdict::rate(&recorder, &telemetry, sealed.telemetry_rows, span_s, TELEMETRY_HZ),
        distance: verdict::rate(&recorder, distance, sealed.distance_rows, span_s, DISTANCE_HZ),
    });
    if let Some(execution_outcome::Attribution::NotEvaluated(outcome)) =
        last_detail.as_ref().and_then(|detail| detail.outcome.as_ref()).and_then(|outcome| outcome.attribution.as_ref())
        && outcome.termination == Termination::Failed as i32
    {
        recorder.fail("Execution Failure", format!("Outcome: {}", outcome.reason));
    }
    let after = (probe::footprint(host.pid()).unwrap_or_default(), probe::footprint(plugin.id()).unwrap_or_default());
    drop(snapshots);
    drop(client);
    let closing = Instant::now();
    // A Failed Shutdown Is Reported With the Run Rather Than Discarding It
    let shutdown_error = host.close().await.err().map(|error| error.to_string());
    let shutdown_s = closing.elapsed().as_secs_f64();
    match &shutdown_error {
        Some(error) => println!("Soak | Host Close Failed After {shutdown_s:.3} s: {error}; Restarting"),
        None => println!("Soak | Host Closed in {shutdown_s:.3} s; Restarting"),
    }
    // Gaps and Failures Are Evidence, Read From the Closed Root Before the Restart Reopens It
    let loss = verdict::evidence(&recorder, &storage, &execution);
    // Reopen the Sealed Root as the Desktop Does After a Restart; a Failed Reopen Is Reported, Not Fatal
    let reopening = Instant::now();
    let reopened = async {
        let host = Host::start(&options.host, &storage, &namespace, &credentials.environment, &output.join("host.log")).await?;
        let restart_s = reopening.elapsed().as_secs_f64();
        let channel = Endpoint::from_shared(host.url.clone())?.connect().await?;
        let client = Client::from_channel(channel.clone(), client_settings(&placement))?;
        let mut snapshots = SnapshotsClient::new(channel).max_decoding_message_size(placement.message_bytes.get());
        let reopened = read(&client, &mut snapshots, &scope, &live, &all, &telemetry, distance).await;
        drop((snapshots, client));
        host.close().await?;
        let reopened = reopened?;
        Ok::<_, Box<dyn Error>>(json!({
            "restart_s": restart_s,
            "refresh_all_ms": reopened.refresh_all_ms,
            "statistics_telemetry_ms": reopened.statistics_telemetry_ms,
            "execution_ms": reopened.execution_ms,
            "document_ms": reopened.document_ms,
            "steps_ms": reopened.steps_ms,
        }))
    }
    .await
    .unwrap_or_else(|error| {
        println!("Soak | Restart Failed: {error}");
        json!({ "error": error.to_string() })
    });
    if let Err(error) = plugin.close().await {
        println!("Soak | Plugin Close Failed: {error}");
    }
    if let Some(mut fabric) = fabric {
        fabric.close().await?;
    }
    // The Host Binary Owns the Platform Credential Store, So It Removes the Root's Credentials Too.
    let removed = Command::from(process::command(&options.host))
        .envs(credentials.environment.iter().cloned())
        .args(["--remove-credentials", "--credential-namespace", namespace.as_str(), "--storage"])
        .arg(&storage)
        .status()
        .await?;
    if !removed.success() {
        println!("Soak | Removing Credentials Exited With {removed}");
    }

    let (storage_bytes, storage_files) = probe::tree(&storage);
    let growth = verdict::growth(&recorder, run_s);
    let wal = verdict::wal(&recorder, &samples, run_s);
    let verdict = verdict::summary(&recorder.take());
    let summary = json!({
        "verdict": verdict,
        "duration_s": started.elapsed().as_secs_f64() - stopping.elapsed().as_secs_f64(),
        "interval_s": options.interval.as_secs_f64(),
        "channels": soak::CHANNELS,
        "platform": format!("{}-{}", env::consts::OS, env::consts::ARCH),
        "finalize": {
            "ended_early": ended_early,
            "stop_s": stop_s,
            "closed_s": closed_s,
            "sealed_s": sealed_s,
            "report_s": report_s,
            "poll_failures": poll_failures,
            "report_on_demand": created,
            "shutdown_s": shutdown_s,
            "shutdown_error": shutdown_error,
        },
        "after_seal": {
            "host_private": after.0.private,
            "host_resident": after.0.resident,
            "plugin_private": after.1.private,
            "plugin_resident": after.1.resident,
            "refresh_all_ms": sealed.refresh_all_ms,
            "statistics_telemetry_ms": sealed.statistics_telemetry_ms,
            "document_ms": sealed.document_ms,
            "steps_ms": sealed.steps_ms,
            "telemetry_rows": sealed.telemetry_rows,
        },
        "after_restart": reopened,
        "sync": options.fabric.as_ref().map(|endpoint| json!({
            "endpoint": endpoint,
            "store": store,
            "shared_s": shared_s,
            "pushed": synced.pushed,
            "pulled": synced.pulled,
            "failure": synced.failure,
            "failed_samples": samples.iter().filter(|sample| sample.sync_failed).count(),
        })),
        "loss": loss,
        "rates": rates,
        "artifacts": artifacts,
        "growth": growth,
        "wal": wal,
        "storage": {
            "bytes": storage_bytes,
            "files": storage_files,
            "database_bytes": probe::size(&storage.join("storage.sqlite3")),
            "wal_bytes": probe::size(&storage.join("storage.sqlite3-wal")),
            "retained_views": probe::views(&storage),
        },
    });
    fs::write(output.join("summary.json"), serde_json::to_string_pretty(&summary)?)?;
    fs::write(output.join("report.html"), report::html(&columns, &samples, &summary))?;
    println!("Soak | Report {}", output.join("report.html").display());
    drop(credentials);
    for failure in verdict["failures"].as_array().into_iter().flatten() {
        println!("Soak | Failed: {} x{}: {}", failure["reason"], failure["count"], failure["detail"]);
    }
    let passed = verdict["passed"].as_bool().unwrap_or_default();
    println!("Soak | {}", if passed { "Passed" } else { "Failed" });
    Ok(passed)
}

fn seconds(timestamp: &prost_types::Timestamp) -> f64 {
    timestamp.seconds as f64 + f64::from(timestamp.nanos) / 1e9
}

/// The Execution's State Once It Has Closed; a Failed Read Counts as Still Running.
async fn ended(client: &Client, execution: &str) -> Option<i32> {
    let detail = time::timeout(READ_TIMEOUT, client.executions.get(execution.to_owned())).await.ok()?.ok()?.execution?;
    let state = detail.summary?.state;
    (state >= ExecutionState::Closed as i32).then_some(state)
}

/// Each Read the Live Page Repeats: Plot Refreshes, Statistics That Rank Every Row, Records, the Document, Steps and the Execution.
async fn read(
    client: &Client, snapshots: &mut SnapshotsClient<Channel>, document: &DocumentScope, live: &[PlotRequest], all: &[PlotRequest],
    telemetry: &str, distance: &str,
) -> Result<Sample> {
    let execution = document.execution_id.as_str();
    let scope = EvidenceScope {
        execution_id: Some(execution.into()),
        ..Default::default()
    };
    let statistics = |stream: String, field: &'static str| {
        let options = EvidenceStatisticsOptions {
            scope: Some(scope.clone()),
            ..Default::default()
        };
        async move {
            Ok::<_, Box<dyn Error>>(
                client.evidence.statistics_with(stream, field, options).await?.statistics.map(|statistics| statistics.count),
            )
        }
    };
    let records = |record: String| {
        let options = EvidenceRecordsListOptions {
            selection: Some(CapturedRecordSelection {
                scope: Some(EvidenceScope {
                    execution_id: Some(execution.into()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        async move { Ok::<_, Box<dyn Error>>(client.evidence.records.list_with(record, options).await?.count) }
    };
    let (refresh_live_ms, _) = timed("Refresh Live Plots", async {
        Ok(snapshots
            .clone()
            .list(SnapshotsListRequest {
                requests: live.to_vec(),
                ..Default::default()
            })
            .await?)
    })
    .await;
    let mut plots = Vec::new();
    for request in all {
        let requests = vec![request.clone()];
        let refresh = async { Ok(snapshots.clone().list(SnapshotsListRequest { requests, ..Default::default() }).await?) };
        plots.push(timed("Refresh Whole-Run Plot", refresh).await.0);
    }
    let refresh_all_ms = plots.iter().sum();
    let (statistics_distance_ms, distance_rows) = timed("Read Distance Statistics", statistics(distance.into(), "meters")).await;
    let (statistics_telemetry_ms, telemetry_rows) = timed("Read Telemetry Statistics", statistics(telemetry.into(), "value")).await;
    let (records_ms, connection_records) = timed("List Connection Records", records(soak::CONNECTION.into())).await;
    let log_matches = records(soak::LOG_MATCHES.into()).await.unwrap_or_default();
    let (execution_ms, _) = timed("Read Execution", async { Ok(client.executions.get(execution.to_owned()).await?) }).await;
    let (document_ms, document_frames) = timed("Read Document", load::document(client, document)).await;
    let (steps_ms, _) = timed("Read Steps", async { Ok(client.executions.steps(execution.to_owned()).await?) }).await;
    let synced = sync::status(client).await.unwrap_or_default();
    let health_events =
        client.evidence.health_events.list(Default::default()).await.map(|events| events.events.len() as u64).unwrap_or_default();
    Ok(Sample {
        elapsed_s: 0.0,
        host: Footprint::default(),
        plugin: Footprint::default(),
        fabric: Footprint::default(),
        storage_bytes: 0,
        storage_files: 0,
        database_bytes: 0,
        wal_bytes: 0,
        retained_views: 0,
        device_files: 0,
        telemetry_rows: telemetry_rows.flatten().unwrap_or_default(),
        distance_rows: distance_rows.flatten().unwrap_or_default(),
        connection_records: connection_records.unwrap_or_default(),
        log_matches,
        health_events,
        refresh_live_ms,
        refresh_all_ms,
        plots,
        statistics_distance_ms,
        statistics_telemetry_ms,
        records_ms,
        execution_ms,
        document_ms,
        document_frames: document_frames.unwrap_or_default(),
        steps_ms,
        sync_pushed: synced.pushed,
        sync_pulled: synced.pulled,
        sync_failed: sync::failed(&synced),
    })
}

/// The Host's Retained Status Log, One Event per Line, to Explain What a Phase Waited On.
async fn logs(client: &Client) -> Result<String> {
    let (mut text, mut page_token, mut at) = (String::new(), String::new(), None);
    loop {
        let page = client
            .status
            .logs
            .list_with(StatusLogsListOptions {
                at: at.clone(),
                page: Some(PageRequest {
                    page_size: 4096,
                    max_bytes: 3_145_728,
                    page_token,
                }),
                ..Default::default()
            })
            .await?;
        for event in &page.events {
            text.push_str(&format!("{event:?}\n"));
        }
        if page.next_page_token.is_empty() {
            return Ok(text);
        }
        (page_token, at) = (page.next_page_token, page.resolved_at);
    }
}

/// A Read's Latency, or NaN When It Fails or Outlasts the Desktop's Timeout: a Slow or Failed Read Is a Finding, Never the End of the Run.
async fn timed<T>(label: &str, future: impl Future<Output = Result<T>>) -> (f64, Option<T>) {
    let started = Instant::now();
    match time::timeout(READ_TIMEOUT, future).await.unwrap_or_else(|_| Err(format!("Exceeded {READ_TIMEOUT:?}").into())) {
        Ok(value) => (started.elapsed().as_secs_f64() * 1000.0, Some(value)),
        Err(error) => {
            println!("Soak | {label} Failed After {:.1} s: {error}", started.elapsed().as_secs_f64());
            (f64::NAN, None)
        }
    }
}

/// Plot Requests for Every Plot Card of the Document, as the Desktop Sends Them for a Live Execution.
fn requests(execution: &str, document: &dokime::Document, window_s: Option<f64>) -> Vec<PlotRequest> {
    let scope = EvidenceScope {
        execution_id: Some(execution.into()),
        ..Default::default()
    };
    document
        .sections
        .iter()
        .flat_map(|section| &section.cards)
        .filter_map(|card| match &card.body {
            Some(Body::Plot(declared)) => plot::request(declared, scope.clone()).ok().map(|request| PlotRequest {
                plot_id: card.metadata.as_ref().map(|metadata| metadata.identifier.clone()),
                max_points: Some(POINTS),
                window_s,
                panel_width: window_s.is_none().then_some(640),
                ..request
            }),
            _ => None,
        })
        .collect()
}

async fn ready(client: &Client, mut entry: harmos_protocol::host::PluginEntry) -> Result<()> {
    let mut watching = client
        .plugins
        .watch_with(PluginsWatchOptions {
            name: Some(entry.name.clone()),
            ..Default::default()
        })
        .await?;
    while entry.state != PluginState::Ready as i32 {
        if let Some(failure) = &entry.failure {
            return Err(format!("Admit Plugin: {}", failure.message).into());
        }
        watching.next().await?.ok_or("Admit Plugin: Keep Its Readiness Watch Open")?;
        entry = client.plugins.get(entry.name).await?.entry.ok_or("Admit Plugin: Keep Its Entry")?;
    }
    Ok(())
}

/// Plan and Admit One Run of the Soak Template, Returning Its Cycle, Execution and Frozen Streams.
async fn admit(client: &Client, options: &Options) -> Result<(String, String, Vec<String>)> {
    let number = |value: f64| SelectionValues {
        values: vec![Value { kind: Some(value::Kind::Number(value)) }],
    };
    let parameters = HashMap::from([
        // The Step Outlasts the Probes; the Driver's Stop Ends It.
        ("duration_s", number(options.duration.as_secs_f64() * 2.0 + 3600.0)),
        ("rotate_s", number(options.rotate_s)),
    ]);
    let suite = client
        .suites
        .list()
        .await?
        .values
        .into_iter()
        .find_map(|suite| suite.metadata.filter(|metadata| metadata.identifier == soak::SUITE))
        .ok_or("Plan Soak: List the OBC Soak Suite")?;
    let selection = RegisteredSelection {
        suite_id: suite.identifier,
        template_id: format!("{}.{}", soak::SUITE, soak::TEMPLATE),
        parameters: parameters
            .into_iter()
            .map(|(key, value)| RegisteredSelectionParametersEntry { key: key.into(), value: Some(value) })
            .collect(),
        ..Default::default()
    };
    let plan = SelectionPlan {
        selections: vec![selection],
        ..Default::default()
    };
    let cases = client.cases.create(plan, true).await?.cases;
    let case = cases.first().ok_or("Plan Soak: Plan One Case")?;
    let streams = match case.origin.as_ref().and_then(|origin| origin.kind.as_ref()) {
        Some(origin::Kind::PluginRun(run)) => run.test_case.as_ref().map(|case| case.streams.clone()).unwrap_or_default(),
        _ => Vec::new(),
    };
    let origins =
        cases.into_iter().map(|case| case.origin.ok_or("Admit Soak: Missing Frozen Origin")).collect::<std::result::Result<_, _>>()?;
    let metadata = dokime::Metadata {
        label: "Soak".into(),
        ..Default::default()
    };
    let cycle = client.cycles.create(origins, metadata, true, String::new()).await?.cycle.ok_or("Admit Soak: Return the Cycle")?.cycle_id;
    let executions = client.executions.list(cycle.clone(), Default::default(), Default::default(), Default::default()).await?;
    let execution = executions
        .executions
        .into_iter()
        .find_map(|execution| execution.summary.map(|summary| summary.execution_id))
        .ok_or("Admit Soak: Return the Execution")?;
    Ok((cycle, execution, streams))
}

fn plugin_placement(endpoint: &str) -> harmos_protocol::host::plugin_placement::Kind {
    harmos_protocol::host::plugin_placement::Kind::Remote(PluginRemote { url: endpoint.into() })
}

/// The Placement the Host Binary Uses.
fn placement() -> PlacementSettings {
    PlacementSettings {
        reconnect_delay: Duration::from_millis(25),
        stream_window: NonZeroUsize::new(8).unwrap(),
        interval_window: INTERVAL_WINDOW,
        interval_lag: INTERVAL_LAG,
        message_bytes: NonZeroUsize::new(4 * 1024 * 1024).unwrap(),
        plugin_load: PLUGIN_LOAD,
    }
}

fn client_settings(placement: &PlacementSettings) -> ClientSettings {
    ClientSettings {
        transfer: StorageTransferSettings { chunk_bytes: Some(1024 * 1024) },
        retained_bytes: placement.message_bytes,
        message_bytes: placement.message_bytes,
        input_items: placement.stream_window,
        input_bytes: placement.message_bytes,
    }
}

/// Seconds, or a Number With an h, m or s Suffix; Negative, Non-Finite and Overflowing Values Are Refused.
fn duration(option: &str, text: &str) -> Result<Duration> {
    let (number, scale) = match text.chars().last() {
        Some('h') => (&text[..text.len() - 1], 3600.0),
        Some('m') => (&text[..text.len() - 1], 60.0),
        Some('s') => (&text[..text.len() - 1], 1.0),
        _ => (text, 1.0),
    };
    number
        .parse::<f64>()
        .ok()
        .and_then(|number| Duration::try_from_secs_f64(number * scale).ok())
        .ok_or_else(|| format!("Soak: Supply {option} as Non-Negative Seconds, Not {text}").into())
}

/// A Duration That Paces the Run; Zero Would Never Advance the Sampling Grid.
fn positive(option: &str, text: &str) -> Result<Duration> {
    Some(duration(option, text)?)
        .filter(|value| !value.is_zero())
        .ok_or_else(|| format!("Soak: Supply a Positive {option}, Not {text}").into())
}

/// Claim a New Run Directory, or an Empty One the Operator Named; Never One Holding an Earlier Run.
fn claim(output: &Path) -> Result<()> {
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::create_dir(output) {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && fs::read_dir(output)?.next().is_some() => {
            Err(format!("Soak: Choose an Empty --output; {} Holds an Earlier Run", output.display()).into())
        }
        Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => Err(error.into()),
        _ => Ok(()),
    }
}

/* === Tests === */

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_refuse_values_that_cannot_pace_a_run() {
        assert_eq!(duration("--rotate", "1.5m").unwrap(), Duration::from_secs(90));
        assert_eq!(duration("--rotate", "0").unwrap(), Duration::ZERO);
        for text in ["-1s", "NaN", "inf", "1e400h"] {
            assert!(duration("--duration", text).is_err(), "{text}");
        }
        assert!(positive("--interval", "0s").is_err());
    }

    #[test]
    fn a_run_refuses_an_output_holding_an_earlier_run() {
        let root = tempfile::tempdir().unwrap();
        let output = root.path().join("run");
        claim(&output).unwrap();
        claim(&output).unwrap();
        fs::write(output.join("samples.csv"), "").unwrap();
        assert!(claim(&output).is_err());
    }
}
