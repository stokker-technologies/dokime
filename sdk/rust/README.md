# Dokime Rust SDK

[![crates.io](https://img.shields.io/crates/v/dokime)](https://crates.io/crates/dokime)
[![docs.rs](https://img.shields.io/docsrs/dokime)](https://docs.rs/dokime)

The `dokime` crate authors Dokime test plugins and drives a running Dokime host
as a client.

## Install

```sh
cargo add dokime
```

## Quick Start

The [`dokime` command](https://github.com/stokker-technologies/dokime#install)
creates a starter project and runs it against a disposable host:

```sh
dokime plugin new my-project --lang rust
cd my-project
mise trust
dokime plugin dev .
```

The starter is one Cargo package with a plugin binary and a client binary. The
plugin stores its records under its own name, and the
[Capture Suite](https://github.com/stokker-technologies/dokime/blob/dev/sdk/rust/examples/starter/src/plugin/suites/capture/confirmation.rs)
owns its steps and criteria. `dokime::testing::Harness` runs a template under
`cargo test` against an in-memory host with a controlled clock and no hardware.

## Author a Suite

```rust
use dokime::{Plugin, Record, Result, Suite};
use dokime::templates::{Context, Criterion, Step, Template};

/// The Operator's Answer.
#[derive(dokime::Record)]
#[dokime(package = "example")]
struct Confirmation {
    #[dokime(label = "Accepted")]
    accepted: bool,
}

struct CaptureSuite;
struct ExamplePlugin;
struct ConfirmationTestTemplate;
impl ConfirmationTestTemplate {
    fn template() -> Template {
        Template {
            records: vec![Confirmation::record().into()],
            steps: vec![Step::new("Confirm", Self::confirm)],
            criteria: vec![Criterion::new("Confirmed", Self::confirmed)],
            ..Template::of::<Self>()
        }
    }
    async fn confirm(ctx: &Context) -> Result<()> {
        let answer = ctx.ask("Continue?", &["Yes", "No"]).await?;
        ctx.record(Confirmation { accepted: answer == "Yes" }).await?;
        Ok(())
    }
    async fn confirmed(ctx: &Context) -> Result<bool> {
        Ok(ctx.records(Confirmation::record()).step(Self::confirm).last().await?.accepted)
    }
}
let suite = Suite { templates: vec![ConfirmationTestTemplate::template()], ..Suite::of::<CaptureSuite>() };
let plugin = Plugin { suites: vec![suite], ..Plugin::of::<ExamplePlugin>("0.1.0") };
```

This declares template `capture.confirmation`, step `capture.confirmation.confirm`,
criterion `capture.confirmation.confirmed` and record `example.confirmation`.
`Plugin::of::<T>`, `Suite::of::<T>()` and `Template::of::<T>()` derive identifiers and
labels from marker names, removing `Plugin`, `Suite` and `TestTemplate` suffixes.
Set `identifier` and `label` in the struct literal to override them. A plugin requires a
nonblank label and can also declare `description`, `tags` and `attributes`.
Steps and criteria use their function names. Anonymous handlers require an explicit `identifier`.
Every declaration is a struct with public fields, composed by value; data alone uses derives.

Operation handlers receive `dokime::operations::Context`; template handlers receive
`dokime::templates::Context`. Both read plugin-owned state through `plugin::<T>()`.
Template state uses `set(value)` and `get::<T>()` and lasts for one execution.
Authors do not declare host requirements.

## Plugin Lifecycle and Registration

Plugin lifecycle hooks use ordinary async operation contexts:

```rust
use dokime::plugin::Lifecycle;

Plugin {
    initialize: Some(Lifecycle::new(async |ctx: &dokime::operations::Context| Ok(()))),
    finalize: Some(Lifecycle::new(async |ctx: &dokime::operations::Context| Ok(()))),
    ..Plugin::of::<ExamplePlugin>("0.1.0")
};
```

The SDK encodes protected `<plugin>.initialize` and `<plugin>.finalize` operations
with empty payloads. Hooks share plugin-owned state with other operations.
Host-backed `ctx.sleep(...)` and `ctx.now()` use the library context's clock.
The product generator retains clock dependencies and excludes duplicate clock resources.

Operation and template contexts accept the library's typed requests and untyped
JSON calls through the same method:

```rust
use dokime::untyped;
use serde_json::json;

let reply = ctx.operation(untyped("example.measure", json!({"channel": 1}))).await?;
```

The host converts protobuf JSON, validates every field, and returns its structured
failure unchanged. An in-process testing host does not simulate operation calls;
exercise these calls against a real host.

`Plugin::run()` and `Plugin::run_with(address)` register with the host selected by `DOKIME_REMOTE` in the process
environment or working-directory `.env`. Managed launches take precedence.
Registration sends the SDK version and uses the plugin identifier as its stable
entry name. Closing the client stops its listener and retains the entry;
`RegisteredPlugin::unregister()` removes it explicitly.

## Streams and Records

A stream or a record is a struct. Each field states its label and unit once, and plots, tiles,
tables and reports read them from there:

```rust
use std::time::Duration;
use dokime::documents::{TimeSeries, Trace};
use dokime::{Record, Row, Stream};

#[derive(dokime::Stream)]
#[dokime(package = "example", label = "Output Rail")]
struct Rail {
    #[dokime(label = "Output Voltage", unit = "V")]
    voltage: f64,
    #[dokime(label = "Load Current", unit = "A")]
    current: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "example")]
struct Trip {
    #[dokime(label = "Reason")]
    reason: String,
}

let rail = TimeSeries { y: vec![Rail::voltage().into(), Rail::current().into()], ..Default::default() };
let second = Rail::named("Channel 2", "channel_2");
let other = Trace::from(second.field(Rail::voltage()));
let at_trip = Rail::voltage().at(Trip::record(), Duration::from_millis(500));
let shorted = Trip::reason().eq("short circuit");
```

The identifier is the struct name in snake case unless `identifier = "..."` states another, and
never comes from a label. `Rail::voltage()` is an expression, so a mistyped field does not compile;
a label or unit stated on a plot wins over the field's. `at` reads the value held when each record
was written and leaves out one older than the tolerance (`None` accepts any age). `Rail::named(label,
identifier)` declares the same fields as another stream. String identifiers remain for data
another plugin owns.

## Observers

An observer's `Streams` type says what one sample answers: one struct, or a tuple for several
streams read together. In a tuple, `Option<T>` answers a stream only sometimes and `Vec<T>`
answers any number of rows. `Schedule` states when it samples and which records it writes.

```rust
use std::time::Duration;
use dokime::{Plugin, Record, Result};
use dokime::operations::Context;
use dokime::plugin::{Observer, ObserverType, Schedule};
use dokime::templates::{RecordType, Template};

#[derive(dokime::Stream)]
#[dokime(package = "example")]
struct Rail {
    #[dokime(label = "Output Voltage", unit = "V")]
    voltage: f64,
}
#[derive(dokime::Stream)]
#[dokime(package = "example")]
struct Heatsink {
    #[dokime(label = "Heatsink Temperature", unit = "°C")]
    temperature: f64,
}
#[derive(dokime::Record)]
#[dokime(package = "example")]
struct Trip {
    #[dokime(label = "Reason")]
    reason: String,
}

#[derive(Default)]
struct RailObserver;
impl Schedule for RailObserver {
    const INTERVAL: Duration = Duration::from_millis(50);

    fn records() -> Vec<RecordType> {
        vec![Trip::record().into()]
    }
}
impl Observer for RailObserver {
    type Streams = (Rail, Heatsink);

    async fn sample(&mut self, _: &Context) -> Result<(Rail, Heatsink)> {
        Ok((Rail { voltage: 12.0 }, Heatsink { temperature: 41.0 }))
    }
}
let template = Template {
    identifier: "soak".into(),
    label: "Soak".into(),
    observers: vec![ObserverType::of::<RailObserver>()],
    ..Template::of::<()>()
};
```

A template that lists an observer gets its streams and records without listing them again; its
`streams` lists only other data: `TemplateStream::from(producer)` for a `Producer` publishing on
its own, `TemplateStream::external(identifier)` for another plugin's stream, or a stream nothing
feeds, which the template's steps write. List an observer in `Plugin { observers, .. }` when it samples
outside a template.

A step that reads many samples at once, such as an oscilloscope trace, writes them to a stream listed
as `streams: vec![Waveform::stream().into()]`:

```rust,ignore
let times = SampleTimes { interval: Duration::from_micros(1), ..SampleTimes::default() };
ctx.sample(Waveform::stream(), &rows, times).await?;
```

Rows are `interval` apart and `start` is the first one's time. Without it the last row lands now, or
the first follows the stream's last sample if that is later; a `start` before that sample is refused.
A long call is sent in parts, so one that is cut short keeps the samples already accepted, and a
retried step adds its samples after those of the failed attempt.
A run that ends without a row in such a stream logs a warning that names it.

Steps and criteria read a stream back as numbers of the field's own type:

```rust,ignore
let voltage = ctx.statistics(Rail::voltage()).step(hold).read().await?;
let settled = voltage.max <= 12.6 && voltage.stddev < 0.05;
```

`min`, `max`, `first` and `last` have the field's type and `sum` is `i128` for whole numbers, so they
stay exact at any size; the mean, the deviation, the median and the percentiles are `f64`. A field
without values is refused; `ctx.samples(Rail::stream()).count().await?` answers whether there are any.
Anything calculated from a field is a `DataExpression` and has no statistics.

Each sampling period starts a fresh instance from `Default` and calls `close` when sampling stops.
`INTERVAL_SETTING` names a plugin duration setting that gives the interval. A failed sample stays a
hole in every stream, the execution gets a note when the observer fails and when it recovers, and
sampling goes on; `const STRICT: bool = true` ends the execution at the first failed sample instead.
`ObserverType::named(streams, create)` builds the observer itself and feeds named streams.
Observers sample with the operation context: `execution_id()` is empty for an unscoped demand and
`get::<T>()` reads what the execution stored.

A `WindowObserver` feeds one fast stream: it answers each granted window at once with one row per
sample, and is listed with `ObserverType::window::<T>()`.

## Parameters

A template's inputs are one struct:

```rust
use dokime::templates::{Template, TemplateParameters};

#[derive(dokime::Parameters)]
struct SweepParameters {
    #[dokime(label = "Load Currents", unit = "A", default = [0.0, 1.0], max_items = 16)]
    loads: Vec<f64>,
    #[dokime(label = "Nominal Voltage", unit = "V", sweep = [12.0, 24.0], min = 0.0)]
    nominal: f64,
    #[dokime(label = "Operator Note")]
    note: Option<String>,
}
struct LoadSweepTestTemplate;
let template = Template { parameters: TemplateParameters::of::<SweepParameters>(), ..Template::of::<LoadSweepTestTemplate>() };
```

A handler reads `ctx.parameters::<SweepParameters>()?`. The field's type gives the parameter's, and
`Option` makes it optional. A `Vec` is one case's ordered input, while `sweep` expands cases;
`choices` limits the values and `#[dokime(flatten)]` includes a shared group. A client creates one
case per value, `client.cases().create::<LoadSweepTestTemplate>([SweepParameters { .. }])`, or
passes `[()]` for the template's own defaults and sweeps.

A criterion returns a `bool`, or what it judged as one `Check` or a `Vec<Check>`:

```rust
use dokime::templates::{Check, Context};

async fn supply(ctx: &Context) -> Result<Vec<Check>> {
    let voltage = ctx.statistics(Rail::voltage()).read().await?;
    Ok(vec![
        Check { min: Some(11.8.into()), unit: "V".into(), ..Check::new("Lowest Voltage", voltage.min) },
        Check { equals: Some("1.4.2".into()), ..Check::new("Firmware", ctx.get::<Bench>()?.firmware.as_str()) },
    ])
}
```

Dokime judges each check and shows its value beside its limits in the app and the report; the
criterion passes when every check does. Limits are inclusive, numbers compare exactly and a value that
is not a number fails. An empty list, or a check without a limit, is an error, as is a criterion that returns an error.

A case runs every declared step and criterion in order. When the parameters decide what runs,
a `Materializer` returns the `Case`; whatever it leaves out stays as declared:

```rust
use dokime::templates::{Case, Context, Materializer};

let materialize = Materializer::new(|parameters: ChannelsParameters| {
    let steps = parameters.channels.into_iter().map(|channel| Step {
        identifier: format!("channel_{channel}"),
        ..Step::with_arguments(format!("Channel {channel}"), measure, channel)
    });
    Ok(Case { steps: Some(steps.collect()), ..Case::default() })
});
let template = Template {
    parameters: TemplateParameters::of::<ChannelsParameters>(),
    steps: vec![Step::with_arguments("Measure", measure, 1)],
    materialize: Some(materialize),
    ..Template::of::<ChannelsTestTemplate>()
};

async fn measure(ctx: &Context, channel: u32) -> Result<()> { .. }
```

A case's steps run functions the template declares, under the policy declared there. The
materializer runs again when the case does, so build the case from the parameters alone.

## Values and Operations

Operations accept `bool`, `String`, `i64` and `f64`; the SDK encodes their well-known
protobuf wrappers. Structured payloads use `#[derive(dokime::Message)]` with
`#[dokime(package = "example")]`.

```rust
use dokime::{Plugin, Result, Visibility};
use dokime::operations::{Context, Operation};
struct ExamplePlugin;
let echo = Operation::new("example.echo", Visibility::Public,
    async |_: &Context, request: String| Ok(request));
let plugin = Plugin { operations: vec![echo], ..Plugin::of::<ExamplePlugin>("0.1.0") };
```

`ctx.ask("Is the Door Closed?", &["Yes", "No"])` asks a question and returns the chosen label. A form is a
struct whose fields are declared like parameters. `ctx.prompt` opens it with the values given and returns the
values submitted:

```rust
#[derive(Default, dokime::Prompt)]
#[dokime(label = "Charger Inspection", description = "Look at the Charger")]
struct Inspection {
    #[dokime(label = "Note", default = "")]
    note: String,
    #[dokime(label = "Supply Voltage", unit = "V", required)]
    supply: Option<f64>,
    #[dokime(label = "Passed", default = false)]
    passed: bool,
}

let inspection = ctx.prompt(Inspection { note: previous, ..Default::default() }, "Look at the Indicator").await?;
```

An `Option` field may stay blank unless it is `required`; the form shows which fields still need an answer.
Dokime adds Submit and Cancel, and a question's choices take the place of Submit. Cancelling returns a failure
with the code `dokime::templates::PROMPT_CANCELLED`, which fails the step and is never retried.

`ctx.records(Trip::record()).last()`
returns a typed value and refuses an empty result; `last_or_none()` accepts one. `.step(measure)`
reads one step's evidence when a single step runs that handler, and `.step("channel_2")` names
one by its identifier. A handler several steps run is refused, and the message lists them.

## Operation Lanes

`dokime::Lane` re-exports the library declaration. Create `let instrument = Lane::serial("instrument");`, assign it with `Operation { lane: Some(instrument.clone()), .. }`, and list it in `Plugin { lanes: vec![instrument], .. }`. `Lane::concurrent("workers", 4)` bounds concurrency; `Lane::unbounded("independent")` is unbounded. Declaration validation rejects undeclared lane references.

## Activation Resources

Implement `dokime::operations::Resource::open(&Context)` and optional `close(&self)`;
list it with `resources: vec![PluginResource::of::<RemoteApi>()]` and call `ctx.resource::<RemoteApi>().await?`.
Resources open lazily once per activation and close in reverse opening order.

`dokime::Error` and `Result<T>` are the library types. `Plugin { failure: Some(Arc::new(mapper)), .. }` maps
application errors preserved by `Error::other(error)`; unmapped errors become Permanent
with their text and operation identity. Read `error.action()` for the caller's next step.
The plugin stores each record type once under its own name, as in `example.trip`, however many
templates and observers list it. Operation and template contexts both write with `record(value).await?`, or `record_as(&named, value).await?` for a named one. Observer records fan out on the host.

A secret is one value, declared and read alike:

```rust
use dokime::Secret;

const TOKEN: Secret = Secret { description: "Signs requests to the bench", ..Secret::new("Remote API Token", "api_token") };
```

List it in `Plugin { secrets: vec![TOKEN], .. }` and read it with `ctx.secret(&TOKEN)`.

## Durable Plugin State

Operation contexts expose `state()?`: call `get::<T>().await?` before
`put(&value).await?` on the same handle. Put compares the observed revision;
conflicts require a fresh read and reapplication within the operation's policy.

## Captures and Followed Files

`dokime::templates::Source` selects files: `Source::plugin(path)` on the plugin's machine,
`Source::host(path)` on the host's, and `Source::ftp(url)` or `Source::ssh(host, path)`
reached from the host. The `include`, `exclude`, `secret` and `newest` fields refine it:
`Source { include: vec!["*.log".into()], ..Source::plugin(path) }`.
SSH sources need a host built with the library's `ssh` feature, which Dokime builds do not
enable for now; other hosts refuse them. A path without includes is one file. An excluded
file is never listed or read, even when an include matches it, and an exclude needs an
include. `newest: true` keeps the newest file of each include. Template handlers capture a
source into execution artifacts:
`ctx.copy` copies it once, `ctx.stream` appends each file's new bytes to one growing
artifact, and `ctx.mirror` copies every new or changed file whole, keeping one artifact per
file that holds its latest version.
Streams and mirrors take their pass interval as an argument: a `Duration`, or
`Interval::Setting(name)` to read a plugin duration setting.
`capture.stop().await?` from any later handler of the execution returns
`CaptureResult { artifacts, gaps }`, where each `CaptureGap { path, offset, reason }`
carries a `CaptureGapReason`. The execution's end stops every capture still running.

```rust
use std::time::Duration;
use dokime::Result;
use dokime::templates::{Context, Source};

async fn soak(ctx: &Context) -> Result<()> {
    ctx.copy(Source::plugin("/etc/device/config.toml"), "config.toml").await?;
    let logs = Source { include: vec!["*.log".into()], ..Source::plugin("/var/log/device") };
    let capture = ctx.stream(logs, "logs", Duration::from_millis(500)).await?;
    ctx.sleep(Duration::from_secs(60)).await?;
    let result = capture.stop().await?;
    ctx.note(format!("Captured {} Logs With {} Gaps", result.artifacts.len(), result.gaps.len())).await?;
    Ok(())
}
```

A `TextObserver` follows its `source()` and matches each complete line against the named
regular expressions in `PATTERNS`. Each hit writes `LogMatch { pattern, file, line, groups }`
to the `<observer>.match` record, `T::matches()`, which `ObserverType::text::<T>()` declares,
with the named groups that took part. The stream `T::stream()` counts the hits of each sample. Lines decode as
UTF-8 with invalid bytes replaced. A trailing partial line waits for its newline until it
holds 1 MiB, then is emitted as a line. Override `sample(&mut self, ctx, lines)` to handle
the `Line { path, text }` values yourself. A `BinaryObserver` registered with
`ObserverType::binary::<T>()` instead hands its `sample(&mut self, ctx, data)` the new `Bytes`
of its one file, a path without includes or `newest` with one include.

```rust
use dokime::Plugin;
use dokime::plugin::{ObserverType, Schedule, TextObserver};
use dokime::templates::Source;

#[derive(Default)]
struct DeviceLog;
impl Schedule for DeviceLog {}
impl TextObserver for DeviceLog {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("fault", r"FAULT (?P<code>\w+)"), ("reboot", r"Booting")];
    fn source(&self) -> Source {
        Source { include: vec!["*.log".into()], ..Source::plugin("/var/log/device") }
    }
}
struct DevicePlugin;
let plugin = Plugin { observers: vec![ObserverType::text::<DeviceLog>()], ..Plugin::of::<DevicePlugin>("0.1.0") };
```

### Limitations

An observer's `close` cannot reach the host, so a follow it opened closes on the
plugin's next text or binary observer sample, or when the plugin stops. `PATTERNS` use
the `regex` crate's syntax, which has no lookaround or backreferences.

## Read Bound Resources

`client.plugins().list()`, `client.cases().list()`, `client.cycles().list()` and
`client.executions().list()` return handles owned by that connection.
`CyclesQuery` and `ExecutionsQuery` select filtered lists through `list_with`.
Paged cycle and execution reads preserve the first durable cut and refuse changed
cuts or repeated continuation tokens. Case, cycle and execution handles support
`refresh()` without creating another resource.

`execution.records(Trip::record())` and `execution.samples(Rail::stream())` support `read()`,
`count()` and `last()`; `read()` loads every row into memory, each with its `value`.
Rows preserve their acknowledged identity, ordinal and exact timestamp;
sample rows also retain receipt time, stream and source.
Readers verify the frozen descriptor digest and message binding before decoding
payloads, and reject empty `last()` selections.

Both take a frozen name as well, as in `records::<Trip>("other.trip")`. `.follow()` yields
each captured row once, then each new row until the execution closes, reopening within
`ConnectionSettings::reconnect_timeout` (10 minutes) without repeating a row.
`execution.on_record(record, handler)` and `execution.on_sample(stream, handler)?.latest()`
run async handlers in arrival order once `run()` or `watch()` is polled; a name selects rows
of the handler's row type. A failing handler or a follow that ends early is logged and the
run continues, and `seal()` returns once every row is handled. `seal()` never fails for them:
it logs the failure count and the first failure once and returns the outcome; after a broken
follow, or handlers that took no row for a whole `reconnect_timeout`, not every row was handled. Seal,
report and evidence retry transient answers; `cycle.save(directory)` writes `report.html`
and `evidence.zip`. While `run()` is polled, the first Ctrl+C (or Ctrl+Break on Windows)
requests `stop()` and the second ends the stream.

Cycle/execution creation, execution controls, cycle sealing, notes and artifacts
offer `_with` methods accepting operation-specific request identity options.
Reuse a request identity with identical inputs when replaying a mutation.
Execution creation derives the same execution UUID from that identity.
Attach bytes, or a file by its path, with `ctx.artifact(ArtifactFile { caption: "Load Step at 5 A".into(),
..ArtifactFile::new("scope/burst-01.png", Path::new("burst-01.png")) })`. The folder comes from the name and the
type from its extension, unless `mime` states it; the caption shows beside the file in the app and the report, and
a file is sent in parts, so its size does not matter. Cycles and executions take the same value.
Their `note()` and `note_with()` write on the calling execution, authored by the plugin's identifier.
Contexts take no request identity: the SDK gives each of their calls its own.

## Run a Template in One Call

`client.run::<LoadSweepTestTemplate>(SweepParameters { .. })` creates one case, runs it in a cycle of its own, seals both
and returns the sealed execution. A selection that makes several cases is refused: `run_all` runs each and returns them
in case order. `run_with` and `run_all_with` prepare the answers to operator prompts by their text or label:

```rust
use dokime::client::{Answers, PromptAnswer, RunOptions};

let seen = PromptAnswer::Fields([("passed".into(), true.into())].into());
let answers = Answers::Named([
    ("Is the Door Closed?".into(), PromptAnswer::Choice("Yes".into())),
    ("Look at the Indicator".into(), seen),
].into());
let run = client.run_with::<LoadSweepTestTemplate>((), RunOptions { answers }).await?;
let points = run.records(LoadPoint::record()).read().await?;
```

A field left out keeps what the step prefilled. `Answers::From` takes a function instead. A prompt without an answer
stops the run with an error, and so does a name no prompt asked. For tests without a host, use the in-memory `Harness`.

## Starter

The [Starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/rust/examples/starter/) is one Cargo package with a plugin binary and a
[Client Flow](https://github.com/stokker-technologies/dokime/blob/dev/sdk/rust/examples/starter/src/bin/client.rs). The client connects through
`DOKIME_REMOTE`, registers its owned listener, creates the confirmation case,
runs it, seals the execution and cycle, saves a timestamped archive in `_output/`
and closes the registration and listener.

The plugin binary calls `plugin()?.run()` without parsing arguments. Launch credentials
select library announcement; otherwise `DOKIME_REMOTE` selects self-registration,
and no remote selects standalone serving.
`register_with` accepts a `PluginRegisterOptions` address override; otherwise
`127.0.0.1:0` selects its owned listener. `client.close()` retains the host entries
and joins their listeners; repeated close is safe.

Cleanup runs after attempted initialization, including failure and cancellation,
and can inspect resources created before initialization failed.

## Development

From a [checkout of this repository](https://github.com/stokker-technologies/dokime#contributing):

```sh
mise -C sdk/rust run build
mise -C sdk/rust run test -- --layer unit
mise -C sdk/rust run test
```

`dokime plugin new my-project --lang rust --from .` (or `DOKIME_NEW_FROM`) creates a
starter from this checkout with a Cargo path dependency on its Rust SDK. The
explicit argument wins over the environment. Without either, the command uses
its embedded starter and the published crate.
