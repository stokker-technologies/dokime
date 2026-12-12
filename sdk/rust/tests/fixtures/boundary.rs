/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

// Exact Publication Boundary Fixture

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

// Third Party Imports

// Local Imports
use dokime::operations;
use dokime::prelude::*;
use dokime::templates::Context;
use dokime::{SettingDeclaration, SettingValue, setting_value};

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

#[derive(dokime::Row)]
#[dokime(package = "execution")]
struct Reading {
    value: f64,
}

/// One Granted Window of Readings, Each Holding the Window's Sample Count.
#[derive(dokime::Message)]
#[dokime(package = "execution")]
struct ReadingColumns {
    value: Vec<f64>,
}

#[derive(dokime::Parameters)]
#[dokime(package = "execution")]
struct CaptureRows {
    rows: u64,
}

#[derive(Default)]
struct Published {
    count: AtomicU64,
}

/// Marks the Lag Template's Scope, Whose Lagging Observer Waits Inside Each Window.
struct Lagging;

/// Counts the Boundary Template's Rows in Its Own Scope; Any Other Demand on the Stream Answers Zero.
#[derive(Default)]
struct Boundary;

/// Two Window Observers at 1 kHz: One Takes the Host Window, One Its Plugin Duration Setting.
#[derive(Default)]
struct GrantedWindow<const SETTING: bool>;

/// One 1 MHz Window Holding More Rows Than the Shared Plugin Publication Pool Admits at Once.
#[derive(Default)]
struct OverflowWindow;

/// Waits 100 ms of Host Time Inside Each Window of the Lag Template's Own Scope.
#[derive(Default)]
struct LagWindow;

/* === Enums === */

/* === Traits === */

/* === Implementations === */

impl Sampling for Boundary {
    type Row = Reading;
    const IDENTIFIER: Option<&'static str> = Some("boundary");
    const LABEL: Option<&'static str> = Some("Boundary Samples");
    const INTERVAL: Duration = Duration::from_millis(1);
}

impl Observer for Boundary {
    async fn sample(&mut self, ctx: &operations::Context) -> Result<Reading> {
        let Ok(published) = ctx.get::<Published>() else {
            return Ok(Reading { value: 0.0 });
        };
        let index = published.count.fetch_add(1, Ordering::SeqCst);
        Ok(Reading { value: index as f64 })
    }
}

impl<const SETTING: bool> Sampling for GrantedWindow<SETTING> {
    type Row = Reading;
    const IDENTIFIER: Option<&'static str> = Some(if SETTING { "window.setting" } else { "window.host" });
    const LABEL: Option<&'static str> = Some(if SETTING { "Setting Window Samples" } else { "Host Window Samples" });
    const INTERVAL: Duration = Duration::from_millis(1);
}

/// Each Sample Holds Its Window's Sample Count.
impl<const SETTING: bool> WindowObserver for GrantedWindow<SETTING> {
    type Columns = ReadingColumns;
    const WINDOW_SETTING: &'static str = if SETTING { "sample_window" } else { "" };

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<ReadingColumns> {
        Ok(ReadingColumns {
            value: vec![window.count as f64; window.count as usize],
        })
    }
}

impl Sampling for OverflowWindow {
    type Row = Reading;
    const IDENTIFIER: Option<&'static str> = Some("window.overflow");
    const LABEL: Option<&'static str> = Some("Overflow Window Samples");
    const INTERVAL: Duration = Duration::from_micros(1);
}

impl WindowObserver for OverflowWindow {
    type Columns = ReadingColumns;
    const WINDOW_SETTING: &'static str = "overflow_window";

    async fn sample(&mut self, _: &operations::Context, window: &Window) -> Result<ReadingColumns> {
        Ok(ReadingColumns { value: vec![0.0; window.count as usize] })
    }
}

impl Sampling for LagWindow {
    type Row = Reading;
    const IDENTIFIER: Option<&'static str> = Some("window.lag");
    const LABEL: Option<&'static str> = Some("Lagging Window Samples");
    const INTERVAL: Duration = Duration::from_millis(1);
}

impl WindowObserver for LagWindow {
    type Columns = ReadingColumns;

    async fn sample(&mut self, ctx: &operations::Context, window: &Window) -> Result<ReadingColumns> {
        if ctx.get::<Lagging>().is_ok() {
            ctx.sleep(Duration::from_millis(100)).await?;
        }
        Ok(ReadingColumns { value: vec![0.0; window.count as usize] })
    }
}

/* === Public Functions === */

/* === Private Functions === */

fn main() -> Result<()> {
    let boundary = Template::of::<()>()
        .identifier("boundary")
        .label("Publication Boundary")
        .parameters(CaptureRows { rows: 1024 })
        .initialize(async |context: &Context| {
            context.set(Published::default());
            Ok(())
        })
        .step(
            Step::new("Capture", async |context: &Context| {
                // A Scoped Sleep Settles After Every Window Due by Its End, So It Spans the Remaining Rows.
                let rows = context.parameters::<CaptureRows>()?.rows;
                let published = context.get::<Published>()?;
                context.sleep(Duration::from_millis(rows.saturating_sub(published.count.load(Ordering::SeqCst)))).await
            })
            .identifier("capture"),
        )
        .uses_observer::<Boundary>();
    let windows = Template::of::<()>()
        .identifier("windows")
        .label("Window Override")
        .parameters(CaptureRows { rows: 1000 })
        .step(
            Step::new("Capture", async |context: &Context| {
                context.sleep(Duration::from_millis(context.parameters::<CaptureRows>()?.rows)).await
            })
            .identifier("capture"),
        )
        .uses_observer::<GrantedWindow<false>>()
        .uses_observer::<GrantedWindow<true>>();
    // The Step's 10 s Sleep Cuts the Hour-Long Overflow Window, While the Real-Clock Connection Demand Never Reaches Its End.
    let overflow = Template::of::<()>()
        .identifier("overflow")
        .label("Window Overflow")
        .step(Step::new("Capture", async |context: &Context| context.sleep(Duration::from_secs(10)).await).identifier("capture"))
        .uses_observer::<OverflowWindow>();
    // The Lag Observer's Wait Advances a Controlled Clock While the Window Stays Unanswered, So the Stream Falls Behind
    // Its Window End.
    let lag = Template::of::<()>()
        .identifier("lag")
        .label("Window Lag")
        .initialize(async |context: &Context| {
            context.set(Lagging);
            Ok(())
        })
        // Short Sleeps Keep a Timer Due Behind Every Lagging Window, So Virtual Time Cannot Jump Past One
        // Before Its Observer's Own Sleep Reaches the Host.
        .step(
            Step::new("Capture", async |context: &Context| {
                for _ in 0..20 {
                    context.sleep(Duration::from_millis(100)).await?;
                }
                Ok(())
            })
            .identifier("capture"),
        )
        .uses_observer::<LagWindow>();
    Plugin::of::<()>("1.0.0")
        .identifier("execution")
        .observer::<Boundary>()
        .window_observer::<GrantedWindow<false>>()
        .window_observer::<GrantedWindow<true>>()
        .window_observer::<OverflowWindow>()
        .window_observer::<LagWindow>()
        .setting(SettingDeclaration {
            minimum: None,
            maximum: None,
            name: "overflow_window".into(),
            title: "Overflow Window".into(),
            description: "Sampling time one window of the overflow stream covers".into(),
            default: Some(SettingValue {
                value: Some(setting_value::Value::Duration(prost_types::Duration { seconds: 3600, nanos: 0 })),
            }),
            ..Default::default()
        })
        .setting(SettingDeclaration {
            minimum: None,
            maximum: None,
            name: "sample_window".into(),
            title: "Sample Window".into(),
            description: "Sampling time one window of the setting stream covers".into(),
            default: Some(SettingValue {
                value: Some(setting_value::Value::Duration(prost_types::Duration { seconds: 0, nanos: 10_000_000 })),
            }),
            ..Default::default()
        })
        .suite(
            Suite::of::<()>()
                .identifier("execution.execution")
                .label("Execution")
                .template(boundary)
                .template(windows)
                .template(overflow)
                .template(lag),
        )
        .run()
}

/* === Tests === */
