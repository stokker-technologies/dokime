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
use dokime::templates::{Capture, CaptureResult, Context, Source};
use dokime::{SettingDeclaration, SettingValue, setting_value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Parameters)]
#[dokime(package = "capture")]
struct Device {
    root: String,
    reports: String,
}

#[derive(dokime::Record)]
#[dokime(package = "capture")]
struct Captured {
    files: u32,
    bytes: u64,
    gaps: u32,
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
        Self {
            root: env::var("DOKIME_CAPTURE_DEVICE").unwrap_or_default(),
        }
    }
}

impl Sampling for DeviceLogObserver {
    type Row = i64;
    const INTERVAL: Duration = Duration::from_millis(20);
}

impl TextObserver for DeviceLogObserver {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("error", r"ERROR (?P<code>\d+)(?: (?P<detail>\w+))?")];

    fn source(&self) -> Source {
        Source::plugin(&self.root).include("device.log")
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let template = |identifier: &str, label: &str| {
        Template::of::<()>().identifier(identifier).label(label).record(captured()).parameters(Device {
            root: String::new(),
            reports: String::new(),
        })
    };
    let copy = template("copy", "Copy Device Files").step(Step::new("Copy", copy));
    let window = template("window", "Stream a Device Window")
        .step(Step::new("Start", stream))
        .step(Step::new("Produce", produce))
        .step(Step::new("Stop", stop));
    let unstopped =
        template("unstopped", "Leave a Stream to the Execution's End").step(Step::new("Start", stream)).step(Step::new("Produce", produce));
    let mirror = template("mirror", "Mirror the Newest Report")
        .step(Step::new("Start", mirror))
        .step(Step::new("Rewrite", rewrite))
        .step(Step::new("Stop", stop));
    let watch = template("watch", "Watch the Device Log").uses_observer::<DeviceLogObserver>().step(Step::new("Watch", watch));
    let ssh = template("ssh", "Copy Over SSH").step(Step::new("Copy", ssh));
    let interval = SettingDeclaration {
        name: "capture_interval".into(),
        title: "Capture Interval".into(),
        default: Some(SettingValue {
            value: Some(setting_value::Value::Duration(prost_types::Duration { seconds: 0, nanos: 50_000_000 })),
        }),
        ..Default::default()
    };
    let suite = Suite::of::<()>().identifier("capture.capture").label("Capture");
    Plugin::of::<()>("1.0.0")
        .identifier("capture")
        .setting(interval)
        .text_observer::<DeviceLogObserver>()
        .suite(suite.template(copy).template(window).template(unstopped).template(mirror).template(watch).template(ssh))
        .run()
}

fn captured() -> Record<Captured> {
    Record::new("captured", "Captured")
}

async fn record(ctx: &Context, result: CaptureResult) -> Result<()> {
    let value = Captured {
        files: result.artifacts.len() as u32,
        bytes: result.artifacts.iter().map(|artifact| artifact.size_bytes).sum(),
        gaps: result.gaps.len() as u32,
    };
    ctx.record(&captured(), value).await?;
    Ok(())
}

async fn copy(ctx: &Context) -> Result<()> {
    let device = ctx.parameters::<Device>()?;
    let copied = ctx.copy(Source::plugin(&device.root).include("**"), "device").await?;
    record(ctx, copied).await
}

async fn ssh(ctx: &Context) -> Result<()> {
    ctx.copy(Source::ssh("device@127.0.0.1", "/var/log/device.log"), "ssh").await?;
    Ok(())
}

async fn stream(ctx: &Context) -> Result<()> {
    let device = ctx.parameters::<Device>()?;
    let capture = ctx.stream(Source::plugin(&device.root).include("*.log"), "window").interval_setting("capture_interval").await?;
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
    let capture = ctx.mirror(Source::plugin(&device.reports).include("*.txt").newest(), "mirror").interval(Duration::from_secs(3600)).await?;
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
    // The Observer's Follow Starts at the Log's End on Its First Sample, So the Device Writes Only After One.
    let pause = Duration::from_millis(20);
    while ctx.statistics(DeviceLogObserver::identifier(), "", "").await?.is_none_or(|statistics| statistics.count == 0) {
        ctx.sleep(pause).await?;
    }
    append(&Path::new(&ctx.parameters::<Device>()?.root).join("device.log"), b"ERROR 42\nINFO ready\n")?;
    while ctx.records(&DeviceLogObserver::matches()).count().await? == 0 {
        ctx.sleep(pause).await?;
    }
    Ok(())
}

fn append(path: &Path, bytes: &[u8]) -> Result<()> {
    OpenOptions::new().append(true).open(path)?.write_all(bytes)?;
    Ok(())
}

/* === Tests === */
