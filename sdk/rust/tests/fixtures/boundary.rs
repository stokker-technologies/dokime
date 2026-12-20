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
use dokime::plugin::Traceability;
use dokime::prelude::*;
use dokime::templates::Context;
use dokime::{Metadata, Setting, SettingKind, TraceabilityEntry, Value, value};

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
    let boundary = Template {
        id: "boundary".into(),
        label: "Publication Boundary".into(),
        parameters: TemplateParameters::of(CaptureRows { rows: 1024 }),
        initialize: Some(Handler::new(async |context: &Context| {
            context.set(Published::default());
            Ok(())
        })),
        steps: vec![Step {
            id: "capture".into(),
            ..Step::new("Capture", async |context: &Context| {
                // A Scoped Sleep Settles After Every Window Due by Its End, So It Spans the Remaining Rows.
                let rows = context.parameters::<CaptureRows>()?.rows;
                let published = context.get::<Published>()?;
                context.sleep(Duration::from_millis(rows.saturating_sub(published.count.load(Ordering::SeqCst)))).await
            })
        }],
        streams: vec![TemplateStream::observer::<Boundary>()],
        ..Template::of::<()>()
    };
    let windows = Template {
        id: "windows".into(),
        label: "Window Override".into(),
        parameters: TemplateParameters::of(CaptureRows { rows: 1000 }),
        steps: vec![Step {
            id: "capture".into(),
            ..Step::new("Capture", async |context: &Context| {
                context.sleep(Duration::from_millis(context.parameters::<CaptureRows>()?.rows)).await
            })
        }],
        streams: vec![TemplateStream::window_observer::<GrantedWindow<false>>(), TemplateStream::window_observer::<GrantedWindow<true>>()],
        ..Template::of::<()>()
    };
    // The Step's 10 s Sleep Cuts the Hour-Long Overflow Window, While the Real-Clock Connection Demand Never Reaches Its End.
    let overflow = Template {
        id: "overflow".into(),
        label: "Window Overflow".into(),
        steps: vec![Step {
            id: "capture".into(),
            ..Step::new("Capture", async |context: &Context| context.sleep(Duration::from_secs(10)).await)
        }],
        streams: vec![TemplateStream::window_observer::<OverflowWindow>()],
        ..Template::of::<()>()
    };
    // The Lag Observer's Wait Advances a Controlled Clock While the Window Stays Unanswered, So the Stream Falls Behind
    // Its Window End.
    let lag = Template {
        id: "lag".into(),
        label: "Window Lag".into(),
        initialize: Some(Handler::new(async |context: &Context| {
            context.set(Lagging);
            Ok(())
        })),
        // Short Sleeps Keep a Timer Due Behind Every Lagging Window, So Virtual Time Cannot Jump Past One
        // Before Its Observer's Own Sleep Reaches the Host.
        steps: vec![Step {
            id: "capture".into(),
            ..Step::new("Capture", async |context: &Context| {
                for _ in 0..20 {
                    context.sleep(Duration::from_millis(100)).await?;
                }
                Ok(())
            })
        }],
        streams: vec![TemplateStream::window_observer::<LagWindow>()],
        ..Template::of::<()>()
    };
    let window = |name: &str, title: &str, description: &str, default| Setting {
        name: name.into(),
        title: title.into(),
        description: description.into(),
        kind: SettingKind::Duration {
            default,
            minimum: None,
            maximum: None,
            choices: Vec::new(),
        },
        required: false,
    };
    let suite = Suite {
        id: "execution.execution".into(),
        label: "Execution".into(),
        templates: vec![boundary, windows, overflow, lag],
        ..Suite::of::<()>()
    };
    Plugin {
        id: "execution".into(),
        label: "Execution".into(),
        traceability: Some(Traceability::new(async |_| {
            Ok(vec![TraceabilityEntry {
                metadata: Some(Metadata {
                    identifier: "model".into(),
                    ..Default::default()
                }),
                value: Some(Value {
                    kind: Some(value::Kind::Text("Sampler".into())),
                }),
                section: "Instrument".into(),
                ..Default::default()
            }])
        })),
        settings: vec![
            window(
                "overflow_window",
                "Overflow Window",
                "Sampling time one window of the overflow stream covers",
                Duration::from_secs(3600),
            ),
            window("sample_window", "Sample Window", "Sampling time one window of the setting stream covers", Duration::from_millis(10)),
        ],
        suites: vec![suite],
        ..Plugin::of::<()>("1.0.0")
    }
    .run()
}

/* === Tests === */
