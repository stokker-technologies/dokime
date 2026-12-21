/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// A Tracking-Shaped Run That Lasts Hours: High-Rate Telemetry, Status Records and Growing Device Logs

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
use crate::IDENTIFIER;
use dokime::documents::{BoxPlot, Document, Histogram, Records, Section, TimeSeries, Trace};
use dokime::operations;
use dokime::plugin::{
    Criterion, Handler, Observer, PluginRecord, PluginStream, Record, Sampling, Step, Suite, Template, TemplateParameters, TemplateStream,
    TextObserver, Window, WindowObserver,
};
use dokime::templates::{Context, Source};
use dokime::{DocumentFilter, Error, FieldReference, FilterOperator, Result, Severity, Value, value};

/* === Constants === */

pub const SUITE: &str = "obc.soak";
pub const TEMPLATE: &str = "run";
/// Telemetry Channels at 1 kHz Each.
pub const CHANNELS: usize = 4;
pub const DISTANCE: &str = "obc.soak_distance";
pub const CONNECTION: &str = "obc.soak_connection";
pub const LOG_MATCHES: &str = "obc.soak_device_log.match";
const LINE_INTERVAL: Duration = Duration::from_millis(100);
const LOG_INTERVAL: Duration = Duration::from_secs(1);
const STATUS_INTERVAL: Duration = Duration::from_secs(1);
const MIRROR_INTERVAL: Duration = Duration::from_secs(10);
const CONNECTION_INTERVAL: Duration = Duration::from_secs(15);

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
#[dokime(package = "obc")]
struct SoakRun {
    duration_s: f64,
    rotate_s: f64,
}

#[derive(dokime::Row)]
#[dokime(package = "obc")]
struct SoakReading {
    value: f64,
}

#[derive(dokime::Message)]
#[dokime(package = "obc")]
struct SoakReadingColumns {
    value: Vec<f64>,
}

#[derive(dokime::Row)]
#[dokime(package = "obc")]
struct SoakDistance {
    meters: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "obc")]
struct SoakConnection {
    event: String,
    sequence: u64,
}

#[derive(dokime::Record)]
#[dokime(package = "obc")]
struct SoakStatus {
    state: String,
    lines: u64,
    files: u64,
}

/// A 1 kHz Sine per Channel, Answered a Whole Host Window at a Time.
#[derive(Default)]
struct Telemetry {
    sample: u64,
}

/// A 10 Hz Deterministic Walk Read One Sample per Call, Like a Tracking Link.
#[derive(Default)]
struct DistanceObserver {
    step: u64,
}

/// Follows the Growing Device Logs for Error Lines.
#[derive(Default)]
struct DeviceLog;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for Telemetry {
    type Row = SoakReading;
    const LABEL: Option<&'static str> = Some("Simulated Signal");
    const INTERVAL: Duration = Duration::from_millis(1);
}

impl WindowObserver for Telemetry {
    type Columns = SoakReadingColumns;

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<SoakReadingColumns> {
        let value = (0..window.count).map(|offset| (TAU * (self.sample + offset) as f64 / 10_000.0).sin()).collect();
        self.sample += window.count;
        Ok(SoakReadingColumns { value })
    }
}

impl Sampling for DistanceObserver {
    type Row = SoakDistance;
    const IDENTIFIER: Option<&'static str> = Some("soak_distance");
    const LABEL: Option<&'static str> = Some("Distance [m]");
    const INTERVAL: Duration = Duration::from_millis(100);
}

impl Observer for DistanceObserver {
    async fn sample(&mut self, _: &operations::Context) -> Result<SoakDistance> {
        // Between 0 and 100 m, So Repeated Runs Compare.
        self.step += 1;
        let step = self.step as f64;
        Ok(SoakDistance {
            meters: 50.0 + 40.0 * (step / 600.0).sin() + 5.0 * (step * 0.37).sin(),
        })
    }
}

impl Sampling for DeviceLog {
    type Row = i64;
    const IDENTIFIER: Option<&'static str> = Some("soak_device_log");
    const LABEL: Option<&'static str> = Some("Device Log");
    const INTERVAL: Duration = Duration::from_secs(1);
}

impl TextObserver for DeviceLog {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("error", r"ERROR (?P<code>\d+)")];

    fn source(&self) -> Source {
        Source {
            include: vec!["*.log".into()],
            ..Source::plugin(logs().to_string_lossy())
        }
    }
}

/* === Public Functions === */

/// Where the Run Writes Its Device Logs on the Plugin's Machine.
pub fn logs() -> PathBuf {
    env::temp_dir().join("obc-soak")
}

/// Qualified Telemetry Stream Identifiers.
pub fn channels() -> Vec<String> {
    (0..CHANNELS).map(|index| format!("{IDENTIFIER}.soak_telemetry_{index}")).collect()
}

/// The Soak Telemetry Channels the Plugin Serves; the Template Declares Its Own Observers.
pub fn observers() -> impl Iterator<Item = PluginStream> {
    channels()
        .into_iter()
        .enumerate()
        .map(|(index, channel)| PluginStream::window_observer_as(channel, format!("Soak Telemetry {index}"), Telemetry::default))
}

/// The Soak Records the Plugin Declares.
pub fn records() -> [PluginRecord; 2] {
    [connection().into(), status().into()]
}

pub fn suite() -> Suite {
    let document = document();
    let template = Template {
        id: TEMPLATE.into(),
        label: "Soak Run".into(),
        description: "Track a link for hours with high-rate telemetry, status records and growing device logs.".into(),
        tags: vec!["soak".into(), "telemetry".into()],
        parameters: TemplateParameters::of(SoakRun { duration_s: 14_400.0, rotate_s: 0.0 }),
        initialize: Some(Handler::new(async |ctx: &Context| ctx.log(Severity::Info, "Soak Started").await)),
        steps: vec![Step {
            id: "track".into(),
            ..Step::new("Track", track)
        }],
        criteria: vec![Criterion {
            id: "recorded".into(),
            ..Criterion::new("Distance Recorded", recorded)
        }],
        streams: [TemplateStream::observer::<DistanceObserver>(), TemplateStream::text_observer::<DeviceLog>()]
            .into_iter()
            .chain(channels().iter().map(TemplateStream::external))
            .collect(),
        execution_document: Some(document.clone().into()),
        cycle_document: Some(document.into()),
        ..Template::of::<()>()
    };
    Suite {
        id: SUITE.into(),
        label: "OBC / Soak".into(),
        templates: vec![template],
        ..Suite::of::<()>()
    }
}

/// Live Plots Shaped Like a Tracking Document: Raw Series, Whole-Run Distributions and Distance at Each Connection Event.
pub fn document() -> Document {
    let distance = || dokime::DataExpression {
        label: "Distance".into(),
        ..FieldReference::new(DISTANCE).field("meters")
    };
    let at = |event: &str, label: &str, description: &str| {
        let sampled = distance().at(CONNECTION);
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
            description: description.into(),
            y: vec![Trace::from(sampled)],
            unit: "m".into(),
            filters: vec![connection],
            ..Default::default()
        }
    };
    // One Stream per Plot, as Plots Joining Streams Re-Read the Joined Stream's History on Every Refresh.
    let telemetry = TimeSeries {
        label: "Simulated Signal".into(),
        id: "soak.telemetry".into(),
        description: "First external telemetry channel's raw value over time.".into(),
        y: vec![Trace::from(FieldReference::new(channels().swap_remove(0)).field("value"))],
        ..Default::default()
    };
    let distance_series = TimeSeries {
        label: "Distance".into(),
        id: "soak.distance".into(),
        description: "Tracked link distance over time.".into(),
        y: vec![Trace::from(distance())],
        unit: "m".into(),
        ..Default::default()
    };
    let histogram = Histogram {
        label: "Distance Histogram".into(),
        id: "soak.histogram".into(),
        description: "How often each link distance occurred over the whole run.".into(),
        y: vec![Trace::from(distance())],
        unit: "m".into(),
        ..Default::default()
    };
    let spread = BoxPlot {
        label: "Distance Spread".into(),
        id: "soak.box".into(),
        description: "Spread of the link distance over the whole run.".into(),
        y: vec![Trace::from(distance())],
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
        ..Section::new("Live Signals")
    };
    let distribution = Section {
        id: "soak.distribution".into(),
        cards: vec![histogram.into(), spread.into()],
        ..Section::new("Distribution")
    };
    let connection = Section {
        id: "soak.connection".into(),
        cards: vec![
            at("connected", "Distance at Connection", "Link distance each time the link connected.").into(),
            at("disconnected", "Distance at Disconnection", "Link distance each time the link dropped.").into(),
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

/* === Private Functions === */

fn connection() -> Record<SoakConnection> {
    Record::new("soak_connection", "Connection")
}

fn status() -> Record<SoakStatus> {
    Record::new("soak_status", "Link Status")
}

/// Write Device Logs and Status Files While Streaming and Mirroring Them, Recording Link Events, Until the Duration or a Stop.
async fn track(ctx: &Context) -> Result<()> {
    let run = ctx.parameters::<SoakRun>()?;
    let root = logs();
    if root.exists() {
        fs::remove_dir_all(&root).map_err(|error| Error::Invalid(format!("Track: Clear {}: {error}", root.display())))?;
    }
    let status_root = root.join("status");
    fs::create_dir_all(&status_root)?;
    ctx.stream(
        Source {
            include: vec!["*.log".into()],
            ..Source::plugin(root.to_string_lossy())
        },
        "logs",
        LOG_INTERVAL,
    )
    .await?;
    ctx.mirror(
        Source {
            include: vec!["status.json".into()],
            ..Source::plugin(status_root.to_string_lossy())
        },
        "status",
        MIRROR_INTERVAL,
    )
    .await?;
    let duration = Duration::from_secs_f64(run.duration_s);
    let started = Instant::now();
    let (mut lines, mut files, mut sequence) = (0u64, 1u64, 0u64);
    let (mut rotated, mut statused, mut mirrored, mut connected) = (started, started, started, started);
    let mut log = log_path(&root, files);
    while started.elapsed() < duration {
        lines += 1;
        let line = if lines.is_multiple_of(50) {
            format!("{lines} ERROR {} link quality dropped\n", lines % 7)
        } else {
            format!("{lines} INFO tracking sample {lines} at {:.3} s\n", started.elapsed().as_secs_f64())
        };
        append(&log, line.as_bytes())?;
        // Devices That Roll Their Logs Are Opt-in; Zero Keeps One Log Growing for the Whole Run.
        if run.rotate_s > 0.0 && rotated.elapsed().as_secs_f64() >= run.rotate_s {
            rotated = Instant::now();
            files += 1;
            log = log_path(&root, files);
        }
        if statused.elapsed() >= STATUS_INTERVAL {
            statused = Instant::now();
            let state = if sequence.is_multiple_of(2) { "tracking" } else { "searching" };
            ctx.record(&status(), SoakStatus { state: state.into(), lines, files }).await?;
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
            ctx.record(&connection(), SoakConnection { event: event.into(), sequence }).await?;
        }
        ctx.sleep(LINE_INTERVAL).await?;
    }
    Ok(())
}

async fn recorded(ctx: &Context) -> Result<bool> {
    let statistics = ctx.statistics("soak_distance", "meters").step(track).read().await?;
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
