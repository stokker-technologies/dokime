/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Tracking-Shaped Plugin That Runs for Hours: High-Rate Telemetry, Status Records and Growing Device Logs

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{env, f64::consts::TAU};

// Third Party Imports

// Local Imports
use dokime::documents::{BoxPlot, Document, Histogram, Records, Section, TimeSeries, Trace};
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::{Context, Source};
use dokime::{FilterOperator, Severity, value};
use dokime_protocol::model::{DocumentFilter, FieldReference, Value};

/* === Constants === */

/// The Plugin Identifier Qualifying Every Stream and Record.
pub const PLUGIN: &str = "soak";
pub const TEMPLATE: &str = "soak.soak.run";
/// The Device Log Directory the Driver Hands to the Plugin.
pub const LOGS: &str = "DOKIME_SOAK_LOGS";
/// High-Rate Channels at 1 kHz.
pub const CHANNELS: &str = "DOKIME_SOAK_CHANNELS";
const LINE_INTERVAL: Duration = Duration::from_millis(100);
const STATUS_INTERVAL: Duration = Duration::from_secs(1);
const MIRROR_INTERVAL: Duration = Duration::from_secs(10);
const CONNECTION_INTERVAL: Duration = Duration::from_secs(15);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

struct SoakPlugin;
struct SoakSuite;
struct RunTemplate;

#[derive(dokime::Parameters)]
#[dokime(package = "soak")]
struct Run {
    duration_s: f64,
    rotate_s: f64,
}

#[derive(dokime::Row)]
#[dokime(package = "soak")]
struct Reading {
    value: f64,
}

#[derive(dokime::Message)]
#[dokime(package = "soak")]
struct ReadingColumns {
    value: Vec<f64>,
}

#[derive(dokime::Row)]
#[dokime(package = "soak")]
struct Distance {
    meters: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "soak")]
struct Connection {
    event: String,
    sequence: u64,
}

#[derive(dokime::Record)]
#[dokime(package = "soak")]
struct Status {
    state: String,
    lines: u64,
    files: u64,
}

/// A 1 kHz Sine per Channel, Answered a Whole Host Window at a Time.
#[derive(Default)]
struct Telemetry {
    sample: u64,
}

/// A 10 Hz Random-Walk Distance Read One Sample per Call, Like a Tracking Link.
#[derive(Default)]
struct DistanceObserver {
    meters: f64,
    step: u64,
}

/// Follows the Growing Device Logs for Error Lines.
struct DeviceLog {
    root: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for Telemetry {
    type Row = Reading;
    const LABEL: Option<&'static str> = Some("Telemetry");
    const INTERVAL: Duration = Duration::from_millis(1);
}

impl WindowObserver for Telemetry {
    type Columns = ReadingColumns;

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<ReadingColumns> {
        let value = (0..window.count).map(|offset| (TAU * (self.sample + offset) as f64 / 10_000.0).sin()).collect();
        self.sample += window.count;
        Ok(ReadingColumns { value })
    }
}

impl Sampling for DistanceObserver {
    type Row = Distance;
    const IDENTIFIER: Option<&'static str> = Some("distance");
    const LABEL: Option<&'static str> = Some("Distance [m]");
    const INTERVAL: Duration = Duration::from_millis(100);
}

impl Observer for DistanceObserver {
    async fn sample(&mut self, _: &operations::Context) -> Result<Distance> {
        // A Deterministic Walk Between 0 and 100 m, So Repeated Runs Compare.
        self.step += 1;
        self.meters = 50.0 + 40.0 * (self.step as f64 / 600.0).sin() + 5.0 * (self.step as f64 * 0.37).sin();
        Ok(Distance { meters: self.meters })
    }
}

impl Default for DeviceLog {
    fn default() -> Self {
        Self { root: env::var(LOGS).unwrap_or_default() }
    }
}

impl Sampling for DeviceLog {
    type Row = i64;
    const IDENTIFIER: Option<&'static str> = Some("device_log");
    const LABEL: Option<&'static str> = Some("Device Log");
    const INTERVAL: Duration = Duration::from_secs(1);
}

impl TextObserver for DeviceLog {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("error", r"ERROR (?P<code>\d+)")];

    fn source(&self) -> Source {
        Source::plugin(&self.root).include("*.log")
    }
}

/* === Public Functions === */

/// Telemetry Channel Identifiers; Templates Select Each by Its Plugin-Qualified Name.
pub fn channels(count: usize) -> Vec<String> {
    (0..count).map(|index| format!("{PLUGIN}.telemetry_{index}")).collect()
}

pub fn run() -> Result<()> {
    let count = env::var(CHANNELS).ok().and_then(|value| value.parse().ok()).unwrap_or(4);
    let channels = channels(count);
    let template = Template {
        id: "run".into(),
        label: "Soak Run".into(),
        parameters: TemplateParameters::of(Run { duration_s: 14_400.0, rotate_s: 180.0 }),
        initialize: Some(Handler::new(async |ctx: &Context| ctx.log(Severity::Info, "Soak Started").await)),
        steps: vec![Step {
            id: "track".into(),
            ..Step::new("Track", track)
        }],
        criteria: vec![Criterion {
            id: "recorded".into(),
            ..Criterion::new("Distance Recorded", recorded)
        }],
        streams: [TemplateStream::observer::<DistanceObserver>(), TemplateStream::observer::<DeviceLog>()]
            .into_iter()
            .chain(channels.iter().map(TemplateStream::external))
            .collect(),
        documents: vec![document(&channels, &str::to_owned).into()],
        ..Template::of::<RunTemplate>()
    };
    let telemetry = channels
        .iter()
        .enumerate()
        .map(|(index, channel)| PluginStream::window_observer_as(channel, format!("Telemetry {index}"), Telemetry::default));
    Plugin {
        id: PLUGIN.into(),
        streams: [PluginStream::observer::<DistanceObserver>(), PluginStream::text_observer::<DeviceLog>()]
            .into_iter()
            .chain(telemetry)
            .collect(),
        records: vec![connection().into(), status().into()],
        suites: vec![Suite {
            id: "soak.soak".into(),
            label: "Soak".into(),
            templates: vec![template],
            ..Suite::of::<SoakSuite>()
        }],
        ..Plugin::of::<SoakPlugin>("1.0.0")
    }
    .run()
}

/* === Private Functions === */

fn connection() -> Record<Connection> {
    Record::new("connection", "Connection")
}

fn status() -> Record<Status> {
    Record::new("status", "Link Status")
}

/// Live Plots Shaped Like the Tracking Document: Raw Series, Whole-Run Distributions and Distance at Each Connection Event.
///
/// `stream` Maps a Plugin-Local Stream to the Identifier the Document Names: Itself When Declared, Qualified When Read Live.
pub fn document(channels: &[String], stream: &dyn Fn(&str) -> String) -> Document {
    let distance = || FieldReference::new(stream("distance")).field("meters");
    let at = |event: &str, label: &str| {
        let sampled = distance().at(format!("{PLUGIN}.connection"));
        let connection = DocumentFilter {
            expression: Some(sampled.clone().detail("event")),
            operator: FilterOperator::Eq as i32,
            value: Some(Value {
                kind: Some(value::Kind::Text(event.into())),
            }),
        };
        Histogram {
            label: label.into(),
            id: format!("soak.{event}"),
            x: Some(sampled),
            unit: "m".into(),
            filters: vec![connection],
            ..Default::default()
        }
    };
    // One Stream per Plot, as Plots Joining Streams Re-Read the Joined Stream's History on Every Refresh.
    let telemetry = TimeSeries {
        label: "Telemetry".into(),
        id: "soak.telemetry".into(),
        traces: vec![Trace::new(FieldReference::new(stream(&channels[0])).field("value"))],
        ..Default::default()
    };
    let distance_series = TimeSeries {
        label: "Distance".into(),
        id: "soak.distance".into(),
        traces: vec![Trace::new(distance())],
        unit: "m".into(),
        ..Default::default()
    };
    let histogram = Histogram {
        label: "Distance Histogram".into(),
        id: "soak.histogram".into(),
        x: Some(distance()),
        unit: "m".into(),
        ..Default::default()
    };
    let spread = BoxPlot {
        label: "Distance Spread".into(),
        id: "soak.box".into(),
        traces: vec![Trace::new(distance())],
        unit: "m".into(),
        ..Default::default()
    };
    let records = Records {
        id: "soak.records".into(),
        ..Default::default()
    };
    let live = Section {
        id: "soak.live".into(),
        cards: vec![telemetry.into(), distance_series.into()],
        ..Section::new("Telemetry")
    };
    let distribution = Section {
        id: "soak.distribution".into(),
        cards: vec![histogram.into(), spread.into()],
        ..Section::new("Distribution")
    };
    let connection = Section {
        id: "soak.connection".into(),
        cards: vec![
            at("connected", "Distance at Connection").into(),
            at("disconnected", "Distance at Disconnection").into(),
            records.into(),
        ],
        ..Section::new("Connection Events")
    };
    Document {
        id: "soak.report".into(),
        sections: vec![live, distribution, connection],
        ..Document::new("Soak Report")
    }
}

/// Write Device Logs and Status Files While Streaming and Mirroring Them, Recording Link Events, Until the Duration or a Stop.
async fn track(ctx: &Context) -> Result<()> {
    let run = ctx.parameters::<Run>()?;
    let root = PathBuf::from(env::var(LOGS).map_err(|_| Error::Invalid(format!("Track: Set {LOGS}")))?);
    let status_root = root.join("status");
    fs::create_dir_all(&status_root)?;
    ctx.stream(Source::plugin(root.to_string_lossy()).include("*.log"), "logs", Duration::from_secs(1)).await?;
    ctx.mirror(Source::plugin(status_root.to_string_lossy()).include("status.json"), "status", MIRROR_INTERVAL).await?;
    let duration = Duration::from_secs_f64(run.duration_s);
    let rotate = Duration::from_secs_f64(run.rotate_s.max(1.0));
    let started = Instant::now();
    let (mut lines, mut files, mut sequence) = (0u64, 1u64, 0u64);
    let (mut rotated, mut statused, mut mirrored, mut connected) = (started, started, started, started);
    let mut log = log_path(&root, files);
    while started.elapsed() < duration && !ctx.stop_requested() {
        lines += 1;
        let line = if lines.is_multiple_of(50) {
            format!("{lines} ERROR {} link quality dropped\n", lines % 7)
        } else {
            format!("{lines} INFO tracking sample {lines} at {:.3} s\n", started.elapsed().as_secs_f64())
        };
        append(&log, line.as_bytes())?;
        if rotated.elapsed() >= rotate {
            rotated = Instant::now();
            files += 1;
            log = log_path(&root, files);
        }
        if statused.elapsed() >= STATUS_INTERVAL {
            statused = Instant::now();
            let state = if sequence.is_multiple_of(2) { "tracking" } else { "searching" };
            ctx.record(&status(), Status { state: state.into(), lines, files }).await?;
        }
        if mirrored.elapsed() >= MIRROR_INTERVAL {
            mirrored = Instant::now();
            fs::write(status_root.join("status.json"), format!("{{\"lines\":{lines},\"files\":{files},\"sequence\":{sequence}}}\n"))?;
            let elapsed = started.elapsed().as_secs_f64();
            ctx.progress((elapsed as u64).min(run.duration_s as u64), run.duration_s as u64, "Track").await?;
        }
        if connected.elapsed() >= CONNECTION_INTERVAL {
            connected = Instant::now();
            sequence += 1;
            let event = if sequence.is_multiple_of(2) { "connected" } else { "disconnected" };
            ctx.record(&connection(), Connection { event: event.into(), sequence }).await?;
        }
        ctx.sleep(LINE_INTERVAL).await?;
    }
    Ok(())
}

async fn recorded(ctx: &Context) -> Result<bool> {
    let statistics = ctx.statistics("distance", "meters", "track").await?;
    Ok(statistics.is_some_and(|statistics| statistics.count > 0))
}

fn log_path(root: &Path, index: u64) -> PathBuf {
    root.join(format!("device-{index:04}.log"))
}

fn append(path: &Path, bytes: &[u8]) -> Result<()> {
    OpenOptions::new().create(true).append(true).open(path)?.write_all(bytes)?;
    Ok(())
}

/* === Tests === */
