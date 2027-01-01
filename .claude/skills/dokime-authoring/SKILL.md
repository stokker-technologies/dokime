---
name: dokime-authoring
description: Author Dokime plugins, suites, steps, criteria, evidence and documents.
---

# Dokime Authoring

Read [Architecture](../../../docs/explanation/architecture.md) for current invariants and the
locked operation grammar. Author plugins with the product SDKs; Rust product
SDK dependencies stop at protocol. The host owns execution sequencing and cleanup.

- [Plugins](references/plugins.md): SDKs, catalog operations and bundle admission.
- [Suites](references/suites.md): materialization, lifecycle and evidence ownership.

The [Rust SDK](../../../docs/guides/sdks/rust.md), [Python SDK](../../../docs/guides/sdks/python.md),
[C# SDK](../../../docs/guides/sdks/csharp.md) and [C++ SDK](../../../docs/guides/sdks/cpp.md) own
language examples. Generate projects with `dokime plugin new <path> --lang <language>`
and run `dokime plugin check` (each starter's `mise run check`) before bundling.
Use explicit invocation scope and operation visibility, pure materialization,
execution-local resources and required cleanup. Query and document values retain
protocol values; supported variants are documented in the [reference](../../../docs/reference/python-authoring.md).

## API Style

Riccardo's blanket rule for every SDK and public API: composition, never nesting.

- Define each value (trace, plot, card, section, document) as a standalone variable
  with a constructor or initializer that takes named fields, then pass it into the
  value that holds it. Collections are passed in as lists.
- Never write fluent setter chains or builders nested inside one another.
- Offer exactly one way to write each thing; never add a chained form beside the
  composed one.
- Methods that derive a new value from an existing one, such as expression
  transforms and arithmetic (`.mean()`, `.at(Status)`, `voltage - voltage.median()`), are fine. Methods that fill
  in a value under construction are not.

```python
# Avoid: nested, chained builders
Section("Supply").plot(time_series(voltage).trace(Trace(current).axis(TraceAxis.RIGHT)).label("Supply Rails"))

# Prefer: standalone values, then compose them
current = Trace(PSU.field("output_current"), axis=TraceAxis.RIGHT)
rails = TimeSeries("Supply Rails", y=[Trace(voltage), current])
supply = Section("Supply", cards=[rails])
```

## Rust

Use `plugins/sidecars/obc/src/` as the reference layout for all plugins. Keep the
root limited to `main.rs`, `lib.rs`, `settings.rs` and an owned `error.rs` only when
needed. `lib.rs` composes inert values from each global module's `catalog()`.
Use today's `initialize`, steps, criteria and `cleanup` lifecycle; materialization
never creates a bench or opens hardware.

```text
src/
  main.rs
  lib.rs
  settings.rs
  device/                 Bench, Charger, Supply, Reading, Power, Fault
  operations/             mod.rs registers every operation; one file per family
  streams/measurement.rs  Shared row, stream and sampler
  records/charger.rs      Events shared by several templates
  prompts/inspection.rs   Form shared by several templates
  suites/
    mod.rs                Suite modules and shared execution glue
    steady_state/
      mod.rs              Suite value listing its templates
      single_phase.rs     Complete template slice
      three_phase.rs
    transient/
      mod.rs
      startup.rs
      overcurrent.rs
      overvoltage.rs
    benchmark/
      mod.rs
      streams.rs
      plots.rs
      observers.rs
      exact_values.rs
```

A template file owns its identifier, `template()`, parameters, steps, criteria,
document and any prompt forms, records, streams, observers or samplers unique to it.
A suite `mod.rs` defines the Suite and lists templates; `suites/mod.rs` contains
module declarations and shared supply, timing, context, wait and capture glue.
Global folders contain only genuinely shared declarations or plugin-lived items.
An `observers/` folder is only for plugin-level observers. Do not lift a unique
thermal survey into a global catalog merely because it is an observer.
Every present global module exposes `catalog()`, including settings and suites.
Register unique template contracts explicitly from `lib.rs`; keep their definitions
in the template file.

Device ownership follows initialization, not the folder name. Create a fresh
`Bench` in template initialization and store it in execution context. Keep its
state, model clock and locks private behind top-level device interfaces; cleanup
powers down and the execution's resource store releases the instance. A manual
charger used by public operations may be plugin-lived and uses plugin stop cleanup.

Streams, records and parameters are structs with derives; everything else is a value
composed by value, with no plugin-local catalog shorthands. Each field states its label
and unit once and documents read them, so do not repeat either on a plot. The struct name
gives the identifier; state `identifier` only to keep a stored name:

```rust
#[derive(dokime::Stream)]
#[dokime(package = "obc.streams")]
struct Output {
    #[dokime(label = "Output Voltage", unit = "V")]
    voltage: f64,
}

#[derive(dokime::Record)]
#[dokime(package = "obc.records")]
struct Fault {
    #[dokime(label = "Fault Code")]
    code: u64,
}

#[derive(dokime::Parameters)]
struct LoadParameters {
    #[dokime(label = "AC RMS Voltage", unit = "V", default = 230.0, min = 0.0, max = 300.0)]
    ac_voltage_v: f64,
    #[dokime(label = "Load Resistance", unit = "Ω", sweep = [80.0, 100.0])]
    load_ohm: f64,
}

impl Schedule for OutputObserver {
    const INTERVAL: Duration = Duration::from_millis(50);
}
impl Observer for OutputObserver {
    type Streams = Output;

    async fn sample(&mut self, ctx: &operations::Context) -> Result<Output> {
        Ok(Output { voltage: self.supply.voltage().await? })
    }
}
```

`type Streams = (Output, Option<Fan>, Vec<Channel>)` feeds several streams from one read.
Refer to fields as `Output::voltage()`, filter with `Fault::code().eq(3_u64)` and align with
`Output::voltage().at(Fault::record(), Duration::from_millis(500))`.
`Output::named("Channel 2", "channel_2")` declares the same fields again. An optional document
slot takes a field with `.into()`, as in `x: Some(Output::voltage().into())`. A document names the value a run's case gives a
parameter as `LoadParameters::ac_voltage_v()`, as in `center: Some(LoadParameters::ac_voltage_v())`; never repeat a limit a
parameter states. Summarize one field with
`ctx.statistics(Output::voltage()).step(apply).read().await?`, refused while the field has no values;
`ctx.samples(Output::stream()).count().await?` answers whether there are any.

Ask a question with `ctx.ask("Is the Door Closed?", &["Yes", "No"])`. A form is a struct with
`#[derive(dokime::Prompt)]` whose fields are declared like parameters;
`ctx.prompt(Inspection { note, ..Default::default() }, None)` opens it filled in and returns it as submitted.
List neither on the template. Never add Submit or Cancel, which every prompt has; a cancelled one fails the step.

Templates, steps, criteria, suites, plugins and operations are structs
with public fields, filled with struct literals over a `new`/`of` default. A template's
`observers` bring their own streams and records; `streams` lists only other data, including
a stream nothing feeds, whose rows a step writes with
`ctx.sample(Trace::stream(), &rows, SampleTimes { interval, ..SampleTimes::default() })`:

```rust
let template = Template {
    identifier: "load".into(),
    label: "Load Test".into(),
    parameters: TemplateParameters::of::<LoadParameters>(),
    observers: vec![ObserverType::of::<OutputObserver>()],
    records: vec![Fault::record().into()],
    initialize: Some(Handler::new(initialize)),
    steps: vec![Step { identifier: "apply".into(), ..Step::new("Apply Load", apply) }],
    criteria: vec![Criterion::new("Within Limit", within_limit)],
    execution_document: Some(document.clone().into()),
    cycle_document: Some(document.into()),
    ..Template::of::<()>()
};
let suite = Suite { identifier: "obc.load".into(), label: "Load".into(), templates: vec![template], ..Suite::of::<()>() };
Plugin {
    operations: operations::catalog(),
    suites: vec![suite],
    ..Plugin::of::<Obc>(env!("CARGO_PKG_VERSION"))
}
.run()
```

A criterion returns the checks it judged, each with its value, inclusive limits and unit, so the app and the
report show how close a run came. Return a `bool` only when there is no value to show:
`Ok(Check { max: Some(20.0.into()), unit: "mV".into(), ..Check::new("Ripple", ripple) })`, a `Vec` for several.
Python returns `Check("Ripple", ripple, max=20.0, unit="mV")` or a list.

Handlers read `ctx.parameters::<LoadParameters>()?` and write `ctx.record(Fault { code: 3 }).await?`.
Create cases with one value each: `client.cases().create::<T>([LoadParameters { .. }])`, or `[()]`
for the template's defaults. Test with `Harness { parameters: CaseParameters::of(LoadParameters { .. }),
answers, start, ..Harness::new(plugin, "obc.load.load") }.run()`. File captures take their interval
as an argument: `ctx.stream(source, "logs", Duration::from_secs(1))` or
`Interval::Setting("capture_interval".into())`. Every SDK has `copy`, `stream` and `mirror`, notes, and text and binary
observers, which follow files a device writes; prefer them to reading and splitting files in a step. Write a named group
as `(?P<code>...)`, in C# as `(?<code>...)`.

Documents are plain structs in `dokime::documents`, composed with struct literals:

```rust
use dokime::documents::{Document, Records, Section, TimeSeries, Trace, TraceAxis};

let current = Trace { axis: TraceAxis::Right, ..Trace::from(Output::current()) };
let rails = TimeSeries {
    label: "Supply Rails".into(),
    columns: Some(6),
    y: vec![Output::voltage().into(), current],
    ..Default::default()
};
let supply = Section { cards: vec![rails.into(), Records::default().into()], ..Section::new("Supply") };
let document = Document { sections: vec![supply], ..Document::new("Load Test") };
```

Identifiers use `<plugin>.<suite>.<template>`; OBC deliberately has no aliases for retired
suites. Single- and three-phase templates take resistance and reactance, test
conversion efficiency and power factor, and share the Measurement sampler.
Balanced three-phase readings expose per-phase RMS values and total input/DC power.
Benchmark templates isolate streams, plots, heavy observers and exact values.

## Python

Import authoring values from `dokime_sdk.templates`. A stream or record is a class
whose annotated `Field`s state each label and unit once; plots, tiles and tables read
them, so do not repeat a label or unit there. The class name gives the identifier;
state `identifier` only to keep a stored name. A template declares its inputs and
evidence in slots: `parameters: LoadParameters` annotates its `Parameters` class, `observers` lists its
observers, which bring their own streams and records, `records` lists the records its
handlers write, and `streams` only streams no listed observer writes. A step that reads many
samples at once, such as an oscilloscope trace, writes them with
`await ctx.sample(Trace, {"voltage": volts}, interval=1e-6)` to a stream in `streams` that no
observer feeds; never store such data as records. Summarize one field with
`await ctx.statistics(Output.voltage, step=self.apply)`: `min`, `max`, `first`, `last` and `sum` keep the
field's type, the rest are floats, and a field without values is refused. Use
`await ctx.samples(Output).count()` where a stream may be empty. Ask a question with
`await ctx.prompt("Is the Door Closed?", choices=["Yes", "No"])`; a form is a `Prompt` class with `Parameter`
fields, and `await ctx.prompt(Inspection(note=previous))` returns it as submitted. Keep execution
resources on the template instance and close them explicitly in cleanup. Keep unique
evidence definitions with the owning template and share only definitions used by
several templates.

```python
from dokime_sdk.templates import Context, Field, Observer, Parameter, Parameters, Record, Stream, TestTemplate, step


class Output(Stream):
    voltage: Field[float] = Field("Output Voltage", unit="V")


class Fault(Record):
    code: Field[int] = Field("Fault Code")


class OutputObserver(Observer):
    streams = (Output,)
    interval = 0.05

    async def sample(self, ctx) -> Output:
        return Output(voltage=await self.supply.voltage())


class LoadParameters(Parameters):
    ac_voltage_v: Parameter[float] = Parameter("AC RMS Voltage", unit="V", default=230.0, min=0.0, max=300.0)
    load_ohm: Parameter[float] = Parameter("Load Resistance", sweep=[80.0, 100.0], unit="Ω")


class LoadTestTemplate(TestTemplate):
    parameters: LoadParameters
    observers = (OutputObserver,)
    records = (Fault,)

    @step("Apply Load")
    async def apply(self, ctx: Context) -> None:
        await self.source.apply(self.parameters.ac_voltage_v)
        await ctx.record(Fault(code=0))
```

One read that fills several streams is one observer: list them all in `streams` and return their rows
together, `return Output(...), Heatsink(...)`; each row's class names its stream.

The annotation states a parameter's type (`bool`, `int`, `UInt64`, `float`, `str`, `File`
or a `list`), and `| None` makes it optional. A list is one case's ordered input, while a
`sweep` expands cases. Every handler, a custom `@materialize` one included, reads
`self.parameters`. Create cases with one value each:
`await client.cases.create(LoadTestTemplate, [LoadParameters(load_ohm=80.0)])`.
Test a template against a throwaway host in one call: `async with host() as client:` from `dokime_sdk.testing`, register
the plugin, then `run = await client.run(LoadTestTemplate, LoadParameters(load_ohm=80.0), answers={"Continue?": "Yes"})`
and read `run.outcome`, `run.criteria` and `run.records(...)`; `run_all` returns one result per case.
`@materialize` returns one `Case(steps=[...], criteria=[...], streams=...)`, and what it
leaves out stays as declared. Steps sharing a handler each state an `identifier` and their
`arguments`, as in `Step("Channel 2", self.measure, identifier="channel_2", arguments={"channel": 2})`;
read one step's evidence with `step="channel_2"`, or `step=self.measure` when only one step runs it.
The materializer runs again when the case does, so read nothing but the parameters in it. The other SDKs
compose the same `Case`: `Materializer::new` and `Step::with_arguments` in Rust, an overridden `Materialize()`
in C#, and a `materialize()` method in C++.
Give every constructor its label first, then what it holds, then named options, as in
`Secret("Remote API Token", identifier="api_token")`; durations are seconds or a `timedelta`.
A template can declare one optional `execution_document` and one optional
`cycle_document`. Assign the same `Document` to both to reuse its sections.
Documents compose `Trace`, the plot kinds (`TimeSeries`, `Xy`, `Contour`, ...),
`Summary`, `Records`, `Section` and `Document` from the same module, as in the
API Style example above; `Section(cards=[...])` takes plots and cards directly.
Every plot kind takes `y` (expressions or `Trace` values) plus only its own options:
`x` on `Xy`, `Trajectory`, `Contour`, `Bar` and `Pie`; `bins` on `Histogram`; `hole`
on `Pie`; `pareto` and `arrangement` on `Bar`; `markers` on `TimeSeries`; and so on.
Reference lines and bands are `ReferenceLine(value)` and `ReferenceBand(min=, max=)`.
Readers can open and close every section. Sections holding plots start closed, and
`Section("Raw Data", collapsed=True)` starts any other one closed; a closed section
loads nothing until it is opened.
`Layout(widths=[2, 1], cards=[...])` arranges cards side by side without a border:
cards fill its relative column widths left to right, then wrap. No widths stacks
them in one column, and layouts nest. Every card value, a layout included, takes
`columns` and `rows` spans: of a section's twelve columns, or of its layout's widths.
Use a layout rather than a nested section when the cards share one heading.
Declare operation payloads as `Model` classes from `dokime_sdk.operations`: a
`Request[Reply]` names its reply model and `Request[None]` replies with nothing. A
handler annotates its `Request` class and returns that reply. Call the plugin's own
operations typed, as in `await ctx.operation(Measure(channel=1))`; call operations
other plugins serve by identifier with a dict, which returns a dict.
Refer to fields as `Output.voltage`; compare them to filter (`Fault.code == 3`) and align
them with `Output.voltage.at(Fault, within=0.5)`. The class names a parameter the same way, as in
`ReferenceLine(LoadParameters.ac_voltage_v)`; each run draws its own case's value. `Output.named("Channel 2",
identifier="channel_2")` declares the same fields again. Queries and subscriptions
return the declared class.
Do not redirect Python environments or require context managers.

## C#

Streams, records and parameters are classes whose properties state each label and unit once;
documents read them, so do not repeat either on a plot. The class name gives the identifier;
state `[Row(label, Identifier = ...)]` only to keep a stored name:

```csharp
public sealed class Output : Dokime.Templates.Stream<Output>
{
  [Field("Output Voltage", Unit = "V")]
  public double Voltage { get; init; }
}

public sealed class Fault : Record<Fault>
{
  [Field("Fault Code")]
  public ulong Code { get; init; }
}

public sealed class OutputObserver : Observer<Output>
{
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(50);
  public override async Task<Output> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    new() { Voltage = await supply.VoltageAsync() };
}

public sealed class LoadParameters : Parameters
{
  [Parameter("AC RMS Voltage", Unit = "V", Min = 0, Max = 300)]
  public double AcVoltageV { get; init; } = 230.0;
  [Parameter("Load Resistance", Unit = "Ω", Sweep = new[] { 80.0, 100.0 })]
  public double LoadOhm { get; init; }
}

public sealed class LoadTestTemplate : TestTemplate<LoadParameters>
{
  public override IReadOnlyList<Observer> Observers => [new OutputObserver()];
  public override IReadOnlyList<RecordType> Records => [typeof(Fault)];

  [Step("Apply Load")]
  public Task Apply(Context context) => context.RecordAsync(new Fault { Code = 0 });
}
```

A property's initializer is its default, `required` means it has none and nullable makes it
optional. Create cases with one value each: `client.Cases.CreateAsync<LoadTestTemplate>([new LoadParameters { ... }])`.
Refer to fields as `Output.Field(row => row.Voltage)`, filter with `Fault.Field(row => row.Code) == 3` and align
with `.At(typeof(Fault), TimeSpan.FromSeconds(0.5))`. Name a parameter as `LoadParameters.Field(row => row.AcVoltageV)`. `Output.Named("Channel 2", "channel_2")` declares the
same fields again. Create observers inside the `Observers` property, since every sampling period opens its own;
derive from `WindowObserver<T>` for fast streams. A step writes samples it read at once with
`await context.SampleAsync(rows, interval: ...)`, to a stream in `Streams` that no observer feeds.
`await context.StatisticsAsync(Output.Field(row => row.Voltage), step: Apply)` returns numbers of the field's
type and is refused while the field has no values; `await context.Samples<Output>().CountAsync()` answers
whether there are any. `await context.PromptAsync("Continue?", ["Yes", "No"])` asks a question; a form is a `Prompt`
class with `[Parameter]` properties, which `await context.PromptAsync(new Inspection { Note = previous })` returns as submitted.
Documents are records with init properties, label first:

```csharp
var current = new Trace(Output.Field(row => row.Current)) { Axis = TraceAxis.Right };
var rails = new TimeSeries("Supply Rails") { Columns = 6, Y = [Output.Field(row => row.Voltage), current] };
var supply = new Section("Supply") { Cards = [rails, new Records()] };
```

Use `ulong` for exact counters. A plugin lists everything it declares in overridden properties
(`Suites`, `Operations`, `Lanes`, `Settings`, `Resources`, `Secrets`); an operation joins a lane with
`[Operation("id", Lane = "name")]`. Execution resources belong to template initialization and cleanup;
plugin operations own only plugin-lived resources.
Capture files with `await context.StreamAsync(Source.Plugin(path, include: ["*.log"]), "logs")` and stop it with
`await capture.StopAsync(context)`; follow a log with a `TextObserver<T>` class that states its `Source` and `Patterns`.

## C++

Include `dokime/dokime.hpp`. A stream, record or parameters value is a struct whose
`definition()` states each field's label and unit once; list every member in it, since a
struct that leaves one out is refused. Rows, observers, parameters and templates live in
`dokime::templates`; document values are aggregates in `dokime::documents`. A template
lists its `steps`, `criteria`, `observers` and `records`, and `streams` only
for streams none of its observers feed; a step writes one that nothing feeds with
`ctx.sample(rows, {.interval = ...})`. `ctx.statistics(Supply::field(&Supply::voltage)).max` is a
number of the field's type, refused while the field has no values; documents read a parameter as
`parameter(&LoadParameters::voltage)`; `ctx.samples<Supply>().count()`
answers whether there are any. `ctx.prompt("Continue?", {"Yes", "No"})` asks a question; a form is a struct whose
`definition()` returns a `Prompt`, and `ctx.prompt(Inspection{.note = previous})` returns it as submitted. A plugin takes a `PluginContents` aggregate
(`suites`, `lanes`, `operations`, `settings`, `resources`, `secrets`, `failure`).
Keep execution benches behind their device interface and explicit cleanup.

```cpp
struct Supply : Stream<Supply> {
  double voltage = 0;
  double current = 0;
  static Row definition() {
    return {.label = "Supply",
            .fields = {Field::of<&Supply::voltage>("Supply Voltage", {.unit = "V"}),
                       Field::of<&Supply::current>("Supply Current", {.unit = "A"})}};
  }
};
struct LoadParameters {
  double voltage = 230.0;
  double load = 80.0;
  static std::vector<Parameter> definition() {
    return {Parameter::of<&LoadParameters::voltage>("AC RMS Voltage", {.unit = "V", .min = 0.0, .max = 300.0}),
            Parameter::of<&LoadParameters::load>("Load Resistance", {.unit = "Ω", .sweep = {80.0, 100.0}})};
  }
};
const auto observer = Observer::from<SupplyObserver>({.interval = std::chrono::milliseconds(50), .records = {Fault::record()}});

using namespace dokime::documents;
const Trace current{.y = Supply::field(&Supply::current), .axis = dokime::TRACE_AXIS_RIGHT};
const TimeSeries rails{
    .label = "Supply Rails", .y = {Supply::field(&Supply::voltage), current}, .columns = 6, .markers = {Fault::record()}};
const Section supply{.label = "Supply", .cards = {rails, Records{}}};
```

Use `std::uint64_t` for exact counters; avoid namespace/type renaming aliases.
Capture files with `ctx.stream(Source::plugin(path, {.include = {"*.log"}}), "logs")` and stop it with `capture.stop(ctx)`;
follow a log with a `TextObserver<T>` struct whose static `source()` and `patterns()` say what to search.
Test against a throwaway host with `dokime::testing::TestHost host;` from `dokime/testing.hpp`, linked as `Dokime::Testing`,
then `host.client().run<LoadTestTemplate>(parameters, answers)`.
