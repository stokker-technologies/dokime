# Dokime Python SDK

[![PyPI](https://img.shields.io/pypi/v/dokime-sdk)](https://pypi.org/project/dokime-sdk/)

`dokime-sdk` (imported as `dokime_sdk`) authors Dokime plugins and drives a
running Dokime host from async Python. It requires Python 3.13 or later.

## Install

```sh
uv add dokime-sdk
```

Add the `polars` extra (`uv add "dokime-sdk[polars]"`) to read captured streams
as Polars data frames.

## Quick Start

The [`dokime` command](https://github.com/stokker-technologies/dokime#install)
creates a starter project and runs it against a disposable host:

```sh
dokime plugin new my-project --lang python
cd my-project
mise trust
dokime plugin dev .
```

The starter holds a confirmation suite, an echo operation and a client flow. See
[Starter](#starter) for what each module does.

## Modules

```python
from dokime_sdk import Plugin, ResultStatus, Suite, connect
from dokime_sdk.operations import Context, Visibility, operation
from dokime_sdk.templates import Field, Record, Stream, TestTemplate, criterion, step
```

The operation and template modules each own a distinct `Context`. Import a
context from its module when authoring that kind of handler. Plugin handlers
reach shared plugin state through `ctx.plugin`.

`ExamplePlugin().identifier` is `example` before and after registration. A class
`identifier` overrides the class-derived identity. Set `label` to override the
class-derived label, which cannot be blank. Plugins can also declare
`description`, `tags` and `attributes`. The plugin binds every local
registration below its identifier: `LayoutSuite` / `TrackingTestTemplate.status`
in `ExamplePlugin` registers `example.layout.tracking.status`. Explicit local
identifiers follow the same rule; `example.status` stays `example.status`.
Qualified stream references and document section and card identifiers stay as written.

## Declarations

A stream or record is a class: its fields are the row, and its name is the
identifier (`LoadPoint` is `load_point`) and the label. State `identifier` or
`label` in the class body to choose another. A field's label and unit are written
once; plots, tiles, tables and reports read them, and a label or unit on a plot wins.

```python
from dokime_sdk.templates import Field, Record, Stream


class Rail(Stream):
    label = "Output Rail"
    voltage: Field[float] = Field("Output Voltage", unit="V")
    current: Field[float] = Field("Load Current", unit="A")


class LoadPoint(Record):
    load: Field[float] = Field("Load", unit="A")
    note: Field[str | None] = Field("Note", default=None)


point = LoadPoint(load=1.5)
heaviest = LoadPoint.load.max()
```

`point.load` is the value `1.5`; `LoadPoint.load` is an expression for plots, tiles
and queries, so a misspelled field fails where it is written. Fields take `float`,
`int`, `UInt64`, `bool`, `str`, `bytes`, a text or int `Enum`, a `Literal` of texts, `date`,
`datetime` with a time zone, `timedelta`, a `Model`, `T | None`, `list[T]` or `dict[str, T]`. Rows are immutable and compare by value.

Comparing a field builds a filter: `LinkChange.event == "connected"`, `Rail.voltage > 12`,
`LinkChange.event.contains("lost")` or `LinkChange.event.exists()`. A comparison is a
filter, never true or false, so an `if` refuses it.
`Rail.voltage.at(LinkChange)` reads the value held when each record was written, its
last sample at or before the record. `within=0.5` leaves out a sample older than that
many seconds, or than a `timedelta`.

`Rail.named("Channel 2", identifier="channel_2")` declares the same fields under
another name, as for the channels of one instrument:

```python
CHANNELS = [Rail.named(f"Channel {number}", identifier=f"channel_{number}") for number in range(8)]
```

A class naming another plugin's stream states the qualified identifier, such as
`identifier = "charger.output"`; its fields must match the owner's by name and type.
Use `field("charger.output", "voltage")` only for names decided at run time.

On a template, `observers` lists the
observers that sample while it runs, and `records` lists the records its handlers
write. A listed observer brings its own streams and records; `streams` lists only the
streams no listed observer writes: another plugin's, a `@stream` producer's, or one the
template's steps write with `ctx.sample`.
Plugin start refuses a `Parameter` declared directly on the template body.

A `Parameters` class declares each parameter as a `Parameter` whose annotation states its
type: `bool`, `int`, `UInt64`, `float`, `str`, `File`, or a `list` of the first five.
`| None` makes it optional. `unit`, `min`, `max`, `choices`, `min_items`, `max_items` and
`media_types` constrain it. The template names the class with an annotation,
`parameters: ConnectionParameters`, and `initialize`, `cleanup`, every step and criterion
and a custom `@materialize` handler read `self.parameters`. A file shipped with the plugin
is a default, as in `default=File.asset("assets/project.xml")`.

One parameters value is one case. Without any, `default` and `sweep` decide, and each
`sweep` value gets its own case:

```python
await client.cases.create(ConnectionTestTemplate, [ConnectionParameters(serial=serial) for serial in ("A1", "A2")])
```

A criterion returns `True` or `False`, or what it judged as one `Check` or a list of them:

```python
@criterion("Supply Within Limits")
async def supply(self, ctx: Context) -> list[Check]:
    voltage = await ctx.statistics(Rail.voltage, step=self.sweep)
    return [
        Check("Lowest Voltage", voltage.min, min=11.8, unit="V"),
        Check("Firmware", self.firmware, equals="1.4.2"),
    ]
```

Dokime judges each check and shows its value beside its limits in the app and the report; the
criterion passes when every check does. Limits are inclusive, numbers compare exactly and a value that
is not a number fails. An empty list, or a check without a limit, is an error, as is a criterion that raises.

A case runs every declared step and criterion in order. When the parameters decide what runs,
a `@materialize` method returns the `Case`; whatever it leaves out stays as declared:

```python
class ChannelsTestTemplate(TestTemplate):
    parameters: ChannelsParameters
    records = (Reading,)

    @materialize
    def channels(self) -> Case:
        return Case(
            steps=[
                Step(f"Channel {channel}", self.measure, identifier=f"channel_{channel}", arguments={"channel": channel})
                for channel in self.parameters.channels
            ]
        )

    @step("Measure")
    async def measure(self, ctx: Context, *, channel: int) -> None: ...
```

`step=` reads one step's evidence: `ctx.records(Reading, step=self.measure)` when a single
step runs the handler, or `step="channel_2"` by identifier. A handler several steps run is
refused, and the message lists their identifiers. On a client's execution, pass the identifier.

`await ctx.statistics(Rail.voltage, step=self.measure)` summarizes one stream field. `min`, `max`, `first`,
`last` and `sum` have the field's own type, so whole numbers stay exact at any size; `mean`, `stddev`,
`median`, `p05`, `p95` and `p99` are floats. A field without values is refused, and so is a calculated
expression. Ask `await ctx.samples(Rail).count()` when a stream may be empty.

```python
from dokime_sdk.templates import Document, Parameter, Parameters, Repeat, Section, TimeSeries, Traceability


class ConnectionParameters(Parameters):
    serial: Parameter[str] = Parameter("Serial")
    channels: Parameter[list[int]] = Parameter("Channels", default=[1, 2], min_items=1, max_items=8)
    mode: Parameter[str] = Parameter("Mode", choices=("fast", "slow"), default="fast")


samples = TimeSeries(y=[Rail.voltage], markers=[LoadPoint])
readings = Section(
    "Readings",
    cards=[samples, Traceability()],
    repeat=Repeat(LoadPoint.note, order_by=LoadPoint.load.max()),
)
report = Document("Measurements", sections=[readings])


class ConnectionTestTemplate(TestTemplate):
    parameters: ConnectionParameters
    records = (LoadPoint,)
    execution_document = report
    cycle_document = report

    @step("Connect")
    async def connect(self, ctx):
        await ctx.record(LoadPoint(load=1.0, note=self.parameters.serial))
```

Each template can declare one optional document per scope. The execution document
shows one run. The cycle document covers all runs of the template in the cycle,
or just the selected case's runs. Plots draw a trace per run and summaries show
a row per run. Reuse the same document for both scopes to share the layout.
Use `await ctx.document(part, section="readings")` to extend the execution document with a
section or a card. Documents, sections, cards and plots are frozen values: two that say the
same are equal, and printing one shows what it states. An `identifier` not stated follows
from the label.

Import these authoring values from `dokime_sdk.templates`. The plugin qualifies every
stream and record reference. Observer rows preserve optional field presence, including
explicit zero values.
Observers are plugin-owned classes. The library starts a fresh instance when sampling demand
begins and calls its optional `close()` when the last sampling scope stops. `streams` names the
streams its samples belong to, `records` the records it writes, and `interval` the seconds between
samples, as a number or a `timedelta`. `sample` is async; wrap a blocking driver call in
`asyncio.to_thread`. An observer uses an operation context and publishes records to the call's
capturing executions.
A failed sample stays a hole in the stream, the execution gets a note when the observer fails and when
it recovers, and sampling goes on; `strict = True` ends the execution at the first failed sample instead.

```python
from dokime_sdk.operations import Context
from dokime_sdk.templates import Observer, TestTemplate


class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.1

    async def sample(self, ctx: Context) -> Rail:
        return Rail(voltage=11.98, current=1.0)


class Capture(TestTemplate):
    observers = (RailObserver,)
```

An observer that reads one instrument for several streams lists them all and returns the rows
one read gave. Each row's class says which stream it belongs to, and a tick may give any
number of rows for any of them; return an empty tuple for none:

```python
class SupplyObserver(Observer):
    streams = (Rail, Heatsink)
    records = (Trip,)
    interval = 0.05

    async def sample(self, ctx: Context) -> tuple[Rail, Heatsink]:
        reading = await self.supply.read()
        if reading.tripped:
            await ctx.record(Trip(reason=reading.fault))
        return Rail(voltage=reading.voltage, current=reading.current), Heatsink(temperature=reading.temperature)
```

A plugin lists in its own `observers` only those no template lists.
The thermal example observer starts each sampling period at 23 °C and approaches
84 °C with each granted sample, retaining its simulated temperature between calls.

For window sampling, take a third argument, `async def sample(self, ctx, window)`, and return
the window's samples as a list of rows, or as a dict of one list or array per field.

A step writes samples it already holds, such as a waveform read from an oscilloscope, to a stream
its template lists in `streams` and nothing else feeds:

```python
class Waveform(Stream):
    voltage: Field[float] = Field("Voltage", unit="V")


class Capture(TestTemplate):
    streams = (Waveform,)

    @step("Capture Waveform")
    async def capture(self, ctx: Context) -> None:
        trace = await asyncio.to_thread(ctx.plugin.scope.read)
        await ctx.sample(Waveform, {"voltage": trace.volts}, interval=trace.interval)
```

Pass a list of rows, or a dict with one list or array per field. Samples are `interval` seconds, or a
`timedelta`, apart. `start` is the first sample's time; without it the last sample lands now, or the
first follows the stream's last one if that is later. A `start` before the stream's last sample is
refused. A long call is sent in parts, so one that is cut short keeps the samples already accepted, and
a retried step adds its samples after those of the failed attempt.
A run that ends without a row in such a stream logs a warning that names it.

Plugin publishers use `@stream(Rail)` on an async generator method of the plugin.
Typed subscriptions use `await ctx.subscribe(Rail, max_item_bytes=...)`. Records, samples and
subscriptions return the declared class.


Use `Ended.time_since(Began)` for elapsed-time document expressions between two records.
Plots take `reference_lines=[ReferenceLine(...)]` and `reference_bands=[ReferenceBand(...)]`.

Stopping a run or closing Dokime ends the current step and skips any remaining
steps and criteria. Cleanup still runs and the execution seals with
`Termination.STOPPED`, retaining the streams and records written so far.
The outcome reason is "Stopped by the Operator" or "Stopped: Dokime Closed".
A step can loop until the operator stops it.

```python
while True:
    await ctx.sleep(10)
```

Pause holds the execution's clock: `ctx.sleep` and sample windows wait until Resume.

Handler exceptions become Permanent failures carrying their identity and exception text.
Declare a plugin-level failure mapper for application exceptions:

```python
from dokime_sdk.operations import OperationError


def remote_failure(error: Exception) -> OperationError | None:
    if isinstance(error, ConnectionError):
        return OperationError("transient", message=str(error), action="Reconnect the Device")
    return None


class ExamplePlugin(Plugin):
    failure = remote_failure
```

Structured `OperationError` values retain their classification and recovery action.
Write a record with `await ctx.record(LoadPoint(load=1.0))`, after the template or observer that writes it
lists the class in its `records`. The plugin gathers every listed record; it has no list of its own.
A template's `await ctx.note(text)` writes on its own execution, authored by the plugin's identifier.
An observer write reaches every execution capturing that call and no other execution.

`await ctx.prompt("Is the Door Closed?", choices=["Yes", "No"])` asks a question and returns the choice. A form is a
class whose fields are declared like parameters:

```python
from dokime_sdk.templates import Parameter, Prompt


class Inspection(Prompt):
    label = "Charger Inspection"
    note: Parameter[str] = Parameter("Note", default="")
    supply: Parameter[float] = Parameter("Supply Voltage", unit="V", min=0)
    passed: Parameter[bool] = Parameter("Passed", default=False)
```

`inspection = await ctx.prompt(Inspection(note=previous), description="Look at the Indicator")` opens it with the values
given and returns an `Inspection` holding the values submitted. A field without a default opens blank and must be
answered unless its type allows `None`. Dokime adds Submit and Cancel, and choices take the place of Submit. Cancelling
raises `PromptCancelled`, which fails the step without another attempt unless it is caught.

A client answers with `client.on_prompt(handler)`: the handler takes a `PromptQuestion` and returns
`PromptAnswer("Yes")`, `PromptAnswer(values={"supply": 12.5, "passed": True})` or `PromptAnswer(cancelled=True)`.
`client.run(..., answers=...)` prepares the answers of one run, see [One Call](#one-call).

Setting bounds are inclusive and use the default's value type. The library
validates defaults at host admission and every saved write:

```python
from dokime_sdk.operations import Setting, Settings


class CaptureSettings(Settings):
    sample_count: int = Setting.integer("Sample Count", default=10, min=0, max=100, description="Samples per Capture")
```

## Operation Calls

Declare operation payloads in code. A `Request[Reply]` model names the `Model` it
replies with, or `Request[None]` for an empty reply. Fields become protobuf fields in
declaration order under the `dokime.user` package, as with the Rust `Message` derive,
so equal payloads share one schema across languages. Fields take `float`, `int`,
`UInt64`, `bool`, `str`, `bytes`, a text or int `Enum`, a `Literal` of texts, `date`, `datetime`
with a time zone, `timedelta`, a `Model`, `T | None`, `list[T]` or
`dict[str, T]`. The handler annotates its request with the `Request` class and returns
its reply; declaring any other payload raises an error that names the fix.

```python
from dokime_sdk.operations import Context, Model, Request, Visibility, operation


class Measured(Model):
    volts: float


class Measure(Request[Measured]):
    channel: int


class Reset(Request[None]):
    pass


@operation("example.measure", visibility=Visibility.PUBLIC)
async def measure(ctx: Context, request: Measure) -> Measured:
    return Measured(volts=3.3)
```

Call the plugin's own operations with their request; the reply is typed. A request
class the plugin does not serve is refused.

```python
@step("Measure")
async def measure(self, ctx: Context) -> None:
    reading = await ctx.operation(Measure(channel=1))
    await ctx.operation(Reset())
```

Call operations other plugins serve by identifier with an optional dict using
protobuf's standard JSON mapping. The host owns JSON conversion, schema validation,
operation admission and failure wording; unknown fields are rejected. An omitted
request sends an empty object, and the reply is a dict. No peer binding or request
declaration is required.

```python
status = await ctx.operation("charger.status", {"channel": 1})
```

Both forms accept `policy=`; the callee's operation policy applies unless the call
supplies an override. Host-clock waits and reads delegate to the library context; the
SDK converts durations and timestamps. Catch `dokime_sdk.operations.OperationError`
and read `error.kind`, `error.code`, `error.message`, `error.action`, `error.operation`
and `error.retry`; `error.to_dict()` returns the same structured evidence, including
host retry decisions.

Declare `failure = remote_failure` on the plugin class to map an exception to an
`OperationError` or return `None`. The library applies this mapper once at its
invocation boundary. Unmapped exceptions become permanent failures containing
the exception text and the handler's operation identity.

## Operation Lanes

`Lane` is re-exported by `dokime_sdk`. Declare `instrument = Lane("instrument", serial=True)`, list it in the plugin class's `lanes = [instrument]`, and select it with `@operation("example.measure", lane=instrument)`. `Lane("workers", concurrent=4)` bounds concurrency; `Lane("independent")` is unbounded. The library validates declarations and rejects an operation whose lane the plugin does not declare.

## Secrets and Resources

Declare resource classes in `resources`, settings classes in `settings`, and secret
names in `secrets`. Handlers look up resources and settings by type without importing
the plugin class. Secrets return UTF-8 text and name the recovery action when missing.
`Secret(label, identifier=..., default="...")` carries a factory value, such as a device's
FTP password: the host stores it under that identifier when the plugin registers while
Secret Storage lacks it, and never replaces a stored secret, so owners change it there.

```python
from datetime import timedelta
from dokime_sdk.operations import Context, Resource, Secret, Setting, Settings


class ConnectionSettings(Settings):
    api_address: str = Setting.text("Remote API Address", default="127.0.0.1:30059")
    dll_timeout: timedelta = Setting.duration("DLL Host Timeout", default=timedelta(seconds=5), max=timedelta(seconds=30))


TOKEN = Secret("Remote API Token", identifier="api_token")


class RemoteApi(Resource):
    async def open(self, ctx: Context) -> None:
        address = ctx.settings(ConnectionSettings).api_address
        token = await ctx.secret(TOKEN)
        self.remote = await Remote.connect(address, token)

    async def close(self) -> None:
        await self.remote.close()


class ConnectionPlugin(Plugin):
    resources = (RemoteApi,)
    settings = (ConnectionSettings,)
    secrets = (TOKEN, Secret("FTP Password", identifier="example.ftp_password", default="admin"))
```

Use `api = await ctx.resource(RemoteApi)` and
`timeout = ctx.settings(ConnectionSettings).dll_timeout`. A resource opens lazily
under a lock, once per activation. Resources close in reverse opening order when
activation ends, including failed initialization or finalization. An unsuccessful
`open` owns the cleanup of its partially initialized state.

Settings are synchronous, read-only activation snapshots loaded before initialization
and refreshed on Retry or restart. Field names are the host setting names, so names
across declared settings classes must be unique. `Setting.flag`, `integer`, `number`,
`text`, and `duration` use the library's typed defaults and inclusive numeric/duration
bounds. Every duration is seconds as a number or a `timedelta`; handlers read a `timedelta`. `choices=(...)` and `required=True` project into the library declaration and are enforced by the host.

## Plugin Lifecycle

Override `async def initialize(self, ctx: dokime_sdk.operations.Context) -> None`
and `async def finalize(self, ctx: dokime_sdk.operations.Context) -> None` on the
plugin class. The SDK encodes protected `<plugin>.initialize` and
`<plugin>.finalize` operations with empty payloads. Both contexts expose the author
instance through `ctx.plugin`; template initialize/cleanup retain execution scope.

## Standard Logging

Use `log = logging.getLogger(__name__)` and ordinary synchronous `log.debug(...)`,
`log.info(...)`, `log.warning(...)` or `log.error(...)` calls. While a handler runs,
records flush to execution evidence before awaited SDK host calls and on return.
Outside execution scopes, records are written to plugin stderr for host diagnostics.

## Captures and Followed Files

`Source` selects files: `Source.plugin(path)` on the plugin's machine, `Source.host(path)`
on the host's, and `Source.ftp(url, secret="api_token")` or `Source.ssh(host, path, secret="api_token")`
reached from the host, where `secret` is a declared secret's identifier. Each takes `include=(...)` and `exclude=(...)` globs. SSH sources
need a host built with the library's `ssh` feature, which Dokime builds do not enable for
now; other hosts refuse them. A path without includes is one file. An excluded file is
never listed or read, even when an include matches it, and an exclude needs an include.
`.newest()` keeps the newest file of each include. Template handlers capture a source into
execution artifacts:
`ctx.copy` copies it once, `ctx.stream` appends each file's new bytes to one growing
artifact, and `ctx.mirror` copies every new or changed file whole, keeping one artifact per
file that holds its latest version.
`await capture.stop()` from any later handler of the
execution returns `CaptureResult(artifacts, gaps)`, where each
`CaptureGap(path, offset, reason)` carries a `CaptureGapReason`. The execution's end
stops every capture still running. `interval_setting` names a duration setting that
replaces `interval`.

```python
from dokime_sdk.templates import Source, TestTemplate, step


class SoakTestTemplate(TestTemplate):
    @step("Soak")
    async def soak(self, ctx):
        await ctx.copy(Source.plugin("/etc/device/config.toml"), "config.toml")
        capture = await ctx.stream(Source.plugin("/var/log/device", include=("*.log",)), "logs", interval=0.5)
        await ctx.sleep(60)
        result = await capture.stop()
        await ctx.note(f"Captured {len(result.artifacts)} Logs With {len(result.gaps)} Gaps")
```

`ctx.artifact` attaches bytes, or a file by its path, which is sent in parts, so its size does not matter:

```python
await ctx.artifact("scope/burst-01.png", Path("burst-01.png"), caption="Load Step at 5 A")
```

The folder comes from the name, and the type from its extension unless `mime` states it. The caption shows beside the
file in the app and the report. Cycles and executions of a client take the same call.

A `TextObserver` follows its `source` and matches each complete line against named
`patterns`. Each hit writes a `LogMatch` with its `pattern`, `file`, `line` and named
`groups`; read them back as `ctx.records(DeviceLog.matches)`. `DeviceLog.stream` counts the hits.
Lines decode with `encoding`, UTF-8 by default
with invalid bytes replaced. A trailing partial line waits for its newline until it
holds 1 MiB, then is emitted as a line. Override the async `sample(self, ctx, lines)`
to handle the `Line(path, text)` values yourself. A `BinaryObserver` instead hands its
async `sample(self, ctx, data)` the new bytes of its one file, a path without includes or
`.newest()` of one include. An override of `close()` calls `super().close()`.

```python
from dokime_sdk.templates import Source, TestTemplate, TextObserver


class DeviceLog(TextObserver):
    source = Source.plugin("/var/log/device", include=("*.log",))
    patterns = {"fault": r"FAULT (?P<code>\w+)", "reboot": r"Booting"}


class SoakTestTemplate(TestTemplate):
    observers = (DeviceLog,)
```

### Limitations

An observer's `close()` cannot reach the host, so a follow it opened closes on the
plugin's next text or binary observer sample, or when the plugin stops.

## Bound Client Flow

```python
client = await connect(connect_timeout=30.0)
try:
    await client.plugins.register(ExamplePlugin())
    cycle = await client.cycle(label="Capture")
    cases = await client.cases.create(ConfirmationTestTemplate)
    for case in cases:
        execution = await cycle.execution(case)
        execution.on_record(Confirmation, lambda row: print(row.value.confirmed))
        execution.on_sample(Temperature, lambda row: print(row.value.ambient), latest=True)
        async for progress in execution.run():
            print(progress.phase)
        outcome = await execution.seal()
        print(outcome.status == ResultStatus.PASSED)
    await cycle.seal()
    report, evidence = await cycle.save("_output")
finally:
    await client.close()
```

`execution.on_record(record, handler)` takes a record class and `execution.on_sample(stream, handler,
latest=False)` a stream class; their handlers receive rows of that class. A name decided at run time
works too: its rows are wire messages, or the class given as `row_type`.
Register them before or during `run()` or `watch()`; they start when `start()`, `run()` or
`watch()` does, or at once if the execution already runs. A record handler receives every `RecordRow` in order until
the execution closes, rows written late included, and `execution.seal()` returns only once
every row the sealed execution holds was handled. A sample handler receives every
`SampleRow` in order until the execution stops running; with `latest=True` it receives the
newest sample each time it is free and skips the samples it was too slow for. All handlers
of one execution run in registration and arrival order: a coroutine function is awaited and
a plain function runs on one worker thread, so device calls stay on one thread. A failing
handler is logged with its name and error through the `dokime_sdk` logger and never stops
the run. Handler follows reconnect like `follow()`; one that ends early is logged the same way.
`execution.seal()` never raises for them: it logs the failure count and the first failure once
and returns the outcome, so the script still saves its report and evidence. After a broken
follow, or handlers that took no row for a whole `reconnect_timeout`, not every row was handled.

`cycle.seal()`, `cycle.report()`, `cycle.evidence()`, `execution.seal()` and
`execution.evidence()` repeat a transient host answer with backoff within
`reconnect_timeout`, and also a cancelled or timed-out answer, which the host gives while
it still freezes a sealed report or archive. Every repeat carries the same request
identity, so a repeated seal returns its original receipt; other failures raise at once.
`cycle.save(directory)` writes `report.html` and `evidence.zip` into the directory,
creating it when missing, and returns both paths.

While `execution.run()` iterates on the main thread, the first Ctrl+C (or Ctrl+Break on
Windows) requests `execution.stop()` once and the iteration continues until the execution
closes; a second Ctrl+C raises `KeyboardInterrupt`. The previous handlers return when the
iteration ends.

A remote client holds no plugin classes: `await client.cases.templates()` lists the
host's catalog, and `client.cases.create(template.identifier, suite=template.suite)`
creates one entry's cases, from a list of dictionaries when it takes parameters. [`examples/remote/rehearse.py`](https://github.com/stokker-technologies/dokime/blob/dev/sdk/python/examples/remote/rehearse.py)
runs one execution through a `.pair` file and saves its report and evidence:
`python rehearse.py lab.pair example.capture.confirmation --answer Yes`.
`await client.operation("example.echo", {"confirmed": True})` calls any client-visible
operation by identifier with a dict in proto field names and returns its reply as a
dict; failures raise `OperationError`.

`execution.start()` and `execution.watch()` also remain available separately.
Live watches (`execution.watch()`, `execution.run()`, `cycle.seal()` and the
`follow()` of records and samples) reopen after a dropped connection, backing off
between attempts. `connect(reconnect_timeout=600.0)` sets how long the host may stay
unreachable; every received frame restarts that window, and once it passes the watch
raises an `OperationError` naming the action. Follows never repeat a row after a reopen.
Closing a client stops its listeners and handlers, retains their host entries and closes its connection.
Registration waits for Ready and refuses unavailable or offline entries while releasing its listener.
Execution sealing and sealed progress require the corresponding host contract;
the SDK reports unsupported contracts explicitly.

### One Call

`client.run` creates one case, runs it in a cycle of its own, seals both and returns the saved result, read as
[Saved Evidence](#saved-evidence) describes. Together with `dokime_sdk.testing.host`, it makes a test:

```python
from dokime_sdk.testing import host


async def test_load_sweep():
    async with host() as client:
        await client.plugins.register(PsuPlugin())
        run = await client.run(LoadSweepTestTemplate, SweepParameters(loads=[0.0, 1.0]))
    assert run.outcome.status is ResultStatus.PASSED
```

`host()` starts the installed `dokime` command as an empty host with a temporary folder and credentials of its own,
and deletes both when the block ends, also after a failure. A template whose sweeps make several cases is refused by
`run`: `client.run_all` runs every case in one cycle and returns a list.

`answers={"Continue?": "Yes", "Look at the Indicator": Inspection(passed=True)}` answers prompts by their text or
label. Only the fields given to the form are sent, so the others keep what the step prefilled. `answers` also takes an
async function like the one `on_prompt` takes. A prompt without an answer stops the run and raises `ValueError`, and so
does a name in `answers` that no prompt asked.

## Saved Evidence

`Evidence.open(path)` reads a saved cycle or execution `evidence.zip`, or the folder
it was extracted to, without a host. A saved execution is read with the names a live one
has: what a live execution awaits, as in `await run.outcome()`, is a plain attribute here.

```python
from dokime_sdk import Evidence

_, archive = await cycle.save("_output")
run = Evidence.open(archive).executions[0]
print(run.outcome.status, run.parameters["limit"], run.artifacts, run.notes)
for criterion in run.criteria:
    print(criterion.label, criterion.status, [(check.label, check.value, check.passed) for check in criterion.checks])
readings = run.records(LoadPoint).read()
frame = run.samples(Rail, fields=[Rail.voltage]).to_polars()
peak = run.statistics(Rail.voltage).max
```

`read()`, `count()`, `last()` and `to_polars()` read records and samples in both places.
`read()` and `to_polars()` load everything selected into memory: pass `read(limit=...)`,
`step="hold"` or, for samples, `between=(start, end)` to read less. A live execution also hands rows
over in parts with `pages()` and as they arrive with `follow()`.

A class finds its rows by the end of their saved name, so `LoadPoint` reads `psu.load_point`; when two
plugins saved the same ending, name one as text. Without the plugin's code,
`run.records("psu.load_point")` and `run.samples("psu.rail")` return each row as a dictionary, `record_types`
and `streams` list the names, and `row_type=` turns such rows into a class.

An artifact's `path` is its file inside the opened archive. Every figure of a saved result's
`statistics` is exact, while the median and percentiles of a whole run that is still open are estimates.
`evidence.verify()` hashes every file against the catalog and names one that differs. Samples need
`pip install dokime-sdk[polars]`. An archive an older Dokime saved is refused: export it again from its host.

## Starter

[The starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/python/examples/starter/) contains one uv project with an installed
`src/starter_project/` package. `dokime plugin new <name> --lang python` substitutes the
project name and its normalized Python package name. There are no root entry
scripts, argument parsing or shipped lockfile. The user's first `uv sync`
creates the lock.

```sh
uv sync
uv run python -m unittest
uv run python -m starter_project.plugin
uv run python -m starter_project
```

The starter calls `await plugin.serve()`. Launch credentials
(`HARMOS_HOST_ENDPOINT` and `HARMOS_LAUNCH_TOKEN`) select the library's authenticated
announcement; otherwise `DOKIME_REMOTE` selects self-registration, and an absent
remote selects standalone serving. These paths do not print readiness output.
Programmatic `client.plugins.register(plugin, address=...)` owns the listener.
Closing that client stops its listener and retains the host entry. Use
`unregister()` explicitly to remove an entry.

The plugin version comes from its
owning installed distribution, including editable installs; a class `version`
overrides that metadata. Source-only plugins must declare a class version.
The package module connects to the host,
registers the plugin, creates a cycle, materializes its template classes and runs
each execution. It prints progress and sealed outcomes, seals the cycle and
writes its evidence archive under `_output/`. Operator questions remain pending
until answered or the execution is stopped. Answer them in the desktop or with
`dokime execution prompt answer EXECUTION --choice Yes`.
`dokime execution list --json` lists all cycles; each execution ID is at
`executions[i].summary.execution_id`. Add `--cycle CYCLE` to narrow the list.
`mise run test` checks the declared suites, template, steps, criterion
and operations, then runs the suite in a throwaway host.

Set `DOKIME_REMOTE` to an HTTP origin or `.pair` file in the process environment
or working-directory `.env`. Explicit connection arguments take precedence, then
the process environment, then `.env`. Listeners bind `127.0.0.1:0` unless a
programmatic registration call supplies an address. Keep secrets in Secret Storage.

## Examples

- [Starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/python/examples/starter/): confirmation suite, public echo operation and client flow.
- [Thermal Soak](https://github.com/stokker-technologies/dokime/blob/dev/sdk/python/examples/thermal_soak.py): the whole test in the main README's pictures, in one file.
- [Thermal](https://github.com/stokker-technologies/dokime/tree/dev/sdk/python/examples/thermal/): parameterized procedure, records, observers and window sampling.
- [Client](https://github.com/stokker-technologies/dokime/blob/dev/sdk/python/examples/client/src/client_example/__main__.py): browse bound cycle handles.

## Development

From a [checkout of this repository](https://github.com/stokker-technologies/dokime#build):

```sh
mise -C sdk/python run prepare
mise -C sdk/python run format
mise -C sdk/python run check
mise -C sdk/python run test -- --layer unit
mise -C sdk/python run example-test
```

The check task verifies formatting, lint, types, strict authored/generated stubs
and the three public modules. Generated wire modules remain private
and tracked. Regenerate through the generation tasks; never edit them by hand.
Repository host stories live in `tests/system/`; their shared host support lives
in `tests/support/`. They require prepared host fixtures and are not shipped in
the starter. Fixture lookup reads the exported build artifacts for `TEST_PROFILE`,
using `dev` when unset; `DOKIME_TEST_HOST` selects a prepared host explicitly.
Installed-wheel and cross-language stories remain repository proof.
