/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Device File Capture Fixture

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::{env, time::Duration};

// Third Party Imports

// Local Imports
use dokime::prelude::*;
use dokime::templates::{Bytes, Capture, CaptureResult, Context, Interval, Source};
use dokime::{ArtifactFile, Setting, SettingKind, operations};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
struct Device {
    #[dokime(label = "Root Folder", default = "")]
    root: String,
    #[dokime(label = "Reports Folder", default = "")]
    reports: String,
}

#[derive(dokime::Record)]
#[dokime(package = "capture", label = "Captured")]
struct Captured {
    #[dokime(label = "Files")]
    files: u32,
    #[dokime(label = "Bytes", unit = "B")]
    bytes: u64,
    #[dokime(label = "Gaps")]
    gaps: u32,
}

/// What the Operator Finds at the Charger.
#[derive(dokime::Prompt)]
#[dokime(label = "Charger Inspection")]
struct Inspection {
    #[dokime(label = "Note", default = "")]
    note: String,
    #[dokime(label = "Supply Voltage", unit = "V", min = 0, required)]
    supply: Option<f64>,
    #[dokime(label = "Passed", default = false)]
    passed: bool,
}

#[derive(dokime::Record)]
#[dokime(package = "capture", label = "Inspected")]
struct Inspected {
    #[dokime(label = "Note")]
    note: String,
    #[dokime(label = "Supply Voltage", unit = "V")]
    supply: Option<f64>,
    #[dokime(label = "Passed")]
    passed: bool,
}

#[derive(dokime::Stream)]
#[dokime(package = "capture", label = "Trace")]
struct Trace {
    #[dokime(label = "New Bytes", unit = "B")]
    bytes: i64,
}

/// Counts the Bytes the Device Trace Gained.
struct TraceObserver {
    root: String,
}

/// Follows the Device Log Under `DOKIME_CAPTURE_DEVICE`; an Error's Detail Is Optional.
struct DeviceLogObserver {
    root: String,
}

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Default for DeviceLogObserver {
    fn default() -> Self {
        Self { root: device() }
    }
}

impl Default for TraceObserver {
    fn default() -> Self {
        Self { root: device() }
    }
}

impl Schedule for TraceObserver {
    const INTERVAL: Duration = Duration::from_millis(20);
}

impl BinaryObserver for TraceObserver {
    type Streams = Trace;

    fn source(&self) -> Source {
        Source::plugin(format!("{}/nested/trace.bin", self.root))
    }

    async fn sample(&mut self, _: &operations::Context, data: Bytes) -> Result<Trace> {
        Ok(Trace { bytes: data.len() as i64 })
    }
}

impl Schedule for DeviceLogObserver {
    const INTERVAL: Duration = Duration::from_millis(20);
}

impl TextObserver for DeviceLogObserver {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("error", r"ERROR (?P<code>\d+)(?: (?P<detail>\w+))?")];

    fn source(&self) -> Source {
        Source {
            include: vec!["device.log".into()],
            ..Source::plugin(&self.root)
        }
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let template = |id: &str, label: &str, steps: Vec<Step>, observers: Vec<ObserverType>| Template {
        identifier: id.into(),
        label: label.into(),
        records: vec![Captured::record().into(), Inspected::record().into()],
        parameters: TemplateParameters::of::<Device>(),
        steps,
        observers,
        ..Template::of::<()>()
    };
    let templates = vec![
        template("copy", "Copy Device Files", vec![Step::new("Copy", copy)], vec![]),
        template(
            "window",
            "Stream a Device Window",
            vec![Step::new("Start", stream), Step::new("Produce", produce), Step::new("Stop", stop)],
            vec![],
        ),
        template(
            "unstopped",
            "Leave a Stream to the Execution's End",
            vec![Step::new("Start", stream), Step::new("Produce", produce)],
            vec![],
        ),
        template(
            "mirror",
            "Mirror the Newest Report",
            vec![Step::new("Start", mirror), Step::new("Rewrite", rewrite), Step::new("Stop", stop)],
            vec![],
        ),
        template("watch", "Watch the Device Log", vec![Step::new("Watch", watch)], vec![ObserverType::text::<DeviceLogObserver>(), ObserverType::binary::<TraceObserver>()]),
        template("inspect", "Inspect the Charger", vec![Step::new("Inspect", inspect)], vec![]),
        template("ssh", "Copy Over SSH", vec![Step::new("Copy", ssh)], vec![]),
    ];
    let interval = Setting {
        identifier: "capture_interval".into(),
        label: "Capture Interval".into(),
        description: String::new(),
        kind: SettingKind::Duration {
            default: Duration::from_millis(50),
            minimum: None,
            maximum: None,
            choices: Vec::new(),
        },
        required: false,
    };
    let suite = Suite {
        identifier: "capture.capture".into(),
        label: "Capture".into(),
        templates,
        ..Suite::of::<()>()
    };
    Plugin {
        identifier: "capture".into(),
        label: "Capture".into(),
        settings: vec![interval],
        suites: vec![suite],
        ..Plugin::of::<()>("1.0.0")
    }
    .run()
}

async fn record(ctx: &Context, result: CaptureResult) -> Result<()> {
    let value = Captured {
        files: result.artifacts.len() as u32,
        bytes: result.artifacts.iter().map(|artifact| artifact.size_bytes).sum(),
        gaps: result.gaps.len() as u32,
    };
    ctx.record(value).await?;
    Ok(())
}

async fn copy(ctx: &Context) -> Result<()> {
    let device = ctx.parameters::<Device>()?;
    let copied = ctx
        .copy(
            Source {
                include: vec!["**".into()],
                ..Source::plugin(&device.root)
            },
            "device",
        )
        .await?;
    record(ctx, copied).await
}

async fn ssh(ctx: &Context) -> Result<()> {
    ctx.copy(Source::ssh("device@127.0.0.1", "/var/log/device.log"), "ssh").await?;
    Ok(())
}

async fn stream(ctx: &Context) -> Result<()> {
    let device = ctx.parameters::<Device>()?;
    let capture = ctx
        .stream(
            Source {
                include: vec!["*.log".into()],
                ..Source::plugin(&device.root)
            },
            "window",
            Interval::Setting("capture_interval".into()),
        )
        .await?;
    ctx.set(capture);
    Ok(())
}

async fn produce(ctx: &Context) -> Result<()> {
    // The Device Appends to Its Existing Log and Creates a New One Inside the Window.
    let root = ctx.parameters::<Device>()?.root;
    append(&Path::new(&root).join("device.log"), b"late\n")?;
    fs::write(Path::new(&root).join("fresh.log"), b"fresh\n")?;
    Ok(())
}

async fn mirror(ctx: &Context) -> Result<()> {
    // Only the Initial Pass and the Final Pass at Stop Run Within the Hour.
    let device = ctx.parameters::<Device>()?;
    let capture = ctx
        .mirror(
            Source {
                include: vec!["*.txt".into()],
                newest: true,
                ..Source::plugin(&device.reports)
            },
            "mirror",
            Duration::from_secs(3600),
        )
        .await?;
    ctx.set(capture);
    Ok(())
}

async fn rewrite(ctx: &Context) -> Result<()> {
    fs::write(Path::new(&ctx.parameters::<Device>()?.reports).join("b.txt"), b"b22\n")?;
    Ok(())
}

async fn stop(ctx: &Context) -> Result<()> {
    let stopped = ctx.get::<Capture>()?.stop().await?;
    record(ctx, stopped).await
}

async fn watch(ctx: &Context) -> Result<()> {
    // Each Observer's Follow Starts at Its File's End on Its First Sample, So the Device Writes Only After One.
    let pause = Duration::from_millis(20);
    while ctx.samples(DeviceLogObserver::stream()).count().await? == 0 || ctx.samples(Trace::stream()).count().await? == 0 {
        ctx.sleep(pause).await?;
    }
    let root = ctx.parameters::<Device>()?.root;
    append(&Path::new(&root).join("device.log"), b"ERROR 42\nINFO ready\n")?;
    append(&Path::new(&root).join("nested/trace.bin"), &[3, 4, 5, 6])?;
    while ctx.records(DeviceLogObserver::matches()).count().await? == 0 || ctx.statistics(Trace::bytes()).read().await?.sum < 4 {
        ctx.sleep(pause).await?;
    }
    Ok(())
}

async fn inspect(ctx: &Context) -> Result<()> {
    let opened = Inspection {
        note: "Cable 2".into(),
        supply: None,
        passed: false,
    };
    let found = ctx.prompt(opened, "Look at the Indicator").await?;
    ctx.note(format!("{} Inspected", found.note)).await?;
    ctx.artifact(ArtifactFile {
        caption: "Load Step at 5 A".into(),
        ..ArtifactFile::new("scope/burst.txt", b"burst\n".to_vec())
    })
    .await?;
    let Inspection { note, supply, passed } = found;
    ctx.record(Inspected { note, supply, passed }).await?;
    Ok(())
}

fn device() -> String {
    env::var("DOKIME_CAPTURE_DEVICE").unwrap_or_default()
}

fn append(path: &Path, bytes: &[u8]) -> Result<()> {
    OpenOptions::new().append(true).open(path)?.write_all(bytes)?;
    Ok(())
}

/* === Tests === */
