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
plugin owns its shared records, and the
[Capture Suite](https://github.com/stokker-technologies/dokime/blob/dev/sdk/rust/examples/starter/src/plugin/suites/capture/confirmation.rs)
owns its steps and criteria. `dokime::testing::Harness` runs a template under
`cargo test` against an in-memory host with a controlled clock and no hardware.

## Author a Suite

```rust
use dokime::{Plugin, Result, Suite};
use dokime::templates::{Context, Criterion, Record, Step, Template};

struct CaptureSuite;
struct ExamplePlugin;
struct ConfirmationTestTemplate;
impl ConfirmationTestTemplate {
    fn confirmation() -> Record<bool> {
        Record::of(Self::confirmation, "Confirmation")
    }
    fn template() -> Template {
        Template {
            records: vec![Self::confirmation().into()],
            steps: vec![Step::new("Confirm", Self::confirm)],
            criteria: vec![Criterion::new("Confirmed", Self::confirmed)],
            ..Template::of::<Self>()
        }
    }
    async fn confirm(ctx: &Context) -> Result<()> {
        let answer = ctx.prompt("Continue?", &["Yes", "No"]).await?;
        ctx.record(&Self::confirmation(), answer == "Yes").await?;
        Ok(())
    }
    async fn confirmed(ctx: &Context) -> Result<bool> {
        ctx.records(&Self::confirmation()).step(Self::confirm).last().await
    }
}
let suite = Suite { templates: vec![ConfirmationTestTemplate::template()], ..Suite::of::<CaptureSuite>() };
let plugin = Plugin { suites: vec![suite], ..Plugin::of::<ExamplePlugin>("0.1.0") };
```

This declares template `capture.confirmation`, step `capture.confirmation.confirm`,
criterion `capture.confirmation.confirmed` and record `capture.confirmation.confirmation`.
`Plugin::of::<T>`, `Suite::of::<T>()` and `Template::of::<T>()` derive identifiers and
labels from marker names, removing `Plugin`, `Suite` and `TestTemplate` suffixes.
Set `id` and `label` in the struct literal to override them. A plugin requires a
nonblank label and can also declare `description`, `tags` and `attributes`.
Steps and criteria use their function names. Anonymous handlers require an explicit `id`.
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

## Observers

Observers are types, one per stream, as in Python. `Sampling` declares the row,
identity and schedule; `Observer` then answers one sample per call, and
`WindowObserver` answers each granted window with a `Columns` message that repeats
every `Row` field.

```rust
use std::time::Duration;
use dokime::{Plugin, Result};
use dokime::operations::Context;
use dokime::plugin::{Observer, Sampling};
use dokime::templates::Template;

#[derive(Default)]
struct TemperatureObserver;
impl Sampling for TemperatureObserver {
    type Row = f64;
    const LABEL: Option<&'static str> = Some("Temperature [°C]");
    const INTERVAL: Duration = Duration::from_millis(100);
}
impl Observer for TemperatureObserver {
    async fn sample(&mut self, _: &Context) -> Result<f64> {
        Ok(21.5)
    }
}
struct ExamplePlugin;
let template = Template { id: "soak".into(), streams: vec![TemplateStream::observer::<TemperatureObserver>()], ..Template::of::<()>() };
let plugin = Plugin { streams: vec![PluginStream::observer::<TemperatureObserver>()], ..Plugin::of::<ExamplePlugin>("0.1.0") };
```

Each sampling period starts a fresh instance from `Default` and calls `close` when
sampling stops. Identifiers derive from the type name by the Python rule
(`temperature_observer`); `IDENTIFIER`, `LABEL`, `INTERVAL`, `INTERVAL_SETTING` and
`WINDOW_SETTING` override the defaults. A failed sample stays a hole in the stream, the
execution gets a note when the observer fails and when it recovers, and sampling goes on;
`const STRICT: bool = true` ends the execution at the first failed sample instead. Documents reference fields with
`T::field("value")`. Many streams of one window observer type register with
`PluginStream::window_observer_as(identifier, label, constructor)` and are selected with
`TemplateStream::external(identifier)`. Observers sample with the operation context: `execution_id()` is
empty for an unscoped demand and `get::<T>()` reads what the execution stored.

## Values and Operations

Records and simple operations accept `bool`, `String`, `i64` and `f64`; the SDK
encodes their well-known protobuf wrappers. Structured rows use `#[derive(Message)]`
or `#[derive(dokime::Record)]` with `#[dokime(package = "example")]` when needed.

```rust
use dokime::{Plugin, Result, Visibility};
use dokime::operations::{Context, Operation};
struct ExamplePlugin;
let echo = Operation::new("example.echo", Visibility::Public,
    async |_: &Context, request: String| Ok(request));
let plugin = Plugin { operations: vec![echo], ..Plugin::of::<ExamplePlugin>("0.1.0") };
```

Declare structured questions with `dokime::templates::Prompt` on the template and
pass the declaration to `ctx.prompt(&question, &[])`. The short text call uses `<template>.question`. The call returns the chosen
label and refuses rejected or unknown actions. `records(&declaration).last()`
returns a typed value and refuses an empty result. `.step(handler)` or
`.step(&step_declaration)` selects one declared step.

## Operation Lanes

`dokime::Lane` re-exports the library declaration. Create `let instrument = Lane::serial("instrument");`, assign it with `Operation { lane: Some(instrument.clone()), .. }`, and list it in `Plugin { lanes: vec![instrument], .. }`. `Lane::concurrent("workers", 4)` bounds concurrency; `Lane::unbounded("independent")` is unbounded. Declaration validation rejects undeclared lane references.

## Activation Resources

Implement `dokime::operations::Resource::open(&Context)` and optional `close(&self)`;
list it with `resources: vec![PluginResource::of::<RemoteApi>()]` and call `ctx.resource::<RemoteApi>().await?`.
Resources open lazily once per activation and close in reverse opening order.

`dokime::Error` and `Result<T>` are the library types. `Plugin { failure: Some(Arc::new(mapper)), .. }` maps
application errors preserved by `Error::other(error)`; unmapped errors become Permanent
with their text and operation identity. Read `error.action()` for the caller's next step.
Declare shared records with `Plugin { records: vec![record.into()], .. }`; operation and template contexts
both expose `record(&record, value).await?`. Observer records fan out on the host.

## Collections and Durable Plugin State

`PluginStream::from(collection)` registers the library `Collection` directly. Declare native
member streams, publish through `CollectionOutput`, select an `interval_setting`,
and acquire/release resources through `on_start`/`on_stop`. The host owns demand,
windows and timestamps. Bind a collection invocation to shared author state with
`operations::Context::from_collection`; never retain an earlier invocation.
Collection sampling requires a product host; the in-process template harness
refuses it rather than running another scheduler.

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
to the `<observer>.match` record, `T::matches()`, which `PluginStream::text_observer::<T>()` declares,
with the named groups that took part. The sample row counts the hits. Lines decode as
UTF-8 with invalid bytes replaced. A trailing partial line waits for its newline until it
holds 1 MiB, then is emitted as a line. Override `sample(&mut self, ctx, lines)` to handle
the `Line { path, text }` values yourself. A `BinaryObserver` registered with
`PluginStream::binary_observer::<T>()` instead hands its `sample(&mut self, ctx, data)` the new `Bytes`
of its one file, a path without includes or `newest` with one include.

```rust
use dokime::Plugin;
use dokime::plugin::{PluginStream, Sampling, TextObserver};
use dokime::templates::Source;

#[derive(Default)]
struct DeviceLog;
impl Sampling for DeviceLog {
    type Row = i64;
}
impl TextObserver for DeviceLog {
    const PATTERNS: &'static [(&'static str, &'static str)] = &[("fault", r"FAULT (?P<code>\w+)"), ("reboot", r"Booting")];
    fn source(&self) -> Source {
        Source { include: vec!["*.log".into()], ..Source::plugin("/var/log/device") }
    }
}
struct DevicePlugin;
let plugin = Plugin { streams: vec![PluginStream::text_observer::<DeviceLog>()], ..Plugin::of::<DevicePlugin>("0.1.0") };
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

`execution.records::<T>(identifier)` supports `all()`, `rows()`, `count()` and
`last()`. `execution.samples::<T>(identifier)` supports `all()` and `rows()`.
Rows preserve their acknowledged identity, ordinal and exact timestamp;
sample rows also retain receipt time, stream and source.
Readers verify the frozen descriptor digest and message binding before decoding
payloads, and reject empty `last()` selections.

`records(..)` and `samples(..)` take a frozen name or a declaration. `.follow()` yields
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
Template contexts also support `artifact()` and `artifact_with()`; they share the
client's fenced upload implementation and attach only to the calling execution.
Their `note()` and `note_with()` write on the calling execution, authored by the plugin's identifier.
Context records, progress, logs, traceability and document mutations also
accept operation-specific request identity options through `_with` methods.

## Starter

The [Starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/rust/examples/starter/) is one Cargo package with a plugin binary and a
[Client Flow](https://github.com/stokker-technologies/dokime/blob/dev/sdk/rust/examples/starter/src/bin/client.rs). The client connects through
`DOKIME_REMOTE`, registers its owned listener, materializes the confirmation case,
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
