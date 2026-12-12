---
name: dokime-authoring
description: Author Dokime plugins, suites, steps, criteria, evidence and documents.
---

# Dokime Authoring

Read [Architecture](../../../docs/project/architecture.md) for current invariants and the
locked operation grammar. Author plugins with the product SDKs; Rust product
SDK dependencies stop at protocol. The host owns execution sequencing and cleanup.

- [Plugins](references/plugins.md): SDKs, catalog operations and bundle admission.
- [Suites](references/suites.md): materialization, lifecycle and evidence ownership.

The [Rust SDK](../../../docs/sdks/rust.md), [Python SDK](../../../sdk/python/README.md),
[C# SDK](../../../docs/sdks/csharp.md) and [C++ SDK](../../../docs/sdks/cpp.md) own
language examples. Generate projects with `dokime new <path> --lang <language>`.
Use explicit invocation scope and operation visibility, pure materialization,
execution-local resources and required cleanup. Query and document values retain
protocol values; supported variants are documented in the execution-host guide.

## API Style

Riccardo's blanket rule for every SDK and public API: composition, never nesting.

- Define each value (trace, plot, card, section, document) as a standalone variable
  with a constructor or initializer that takes named fields, then pass it into the
  value that holds it. Collections are passed in as lists.
- Never write fluent setter chains or builders nested inside one another.
- Offer exactly one way to write each thing; never add a chained form beside the
  composed one.
- Methods that derive a new value from an existing one, such as expression
  transforms (`.mean()`, `.scale(2)`, `.at("status")`), are fine. Methods that fill
  in a value under construction are not.

```python
# Avoid: nested, chained builders
Section("Supply").plot(time_series(voltage).trace(Trace(current).axis(TraceAxis.RIGHT)).label("Supply Rails"))

# Prefer: standalone values, then compose them
current = Trace(PSU.field("output_current"), axis=TraceAxis.RIGHT)
rails = TimeSeries("Supply Rails", traces=[Trace(voltage), current])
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
document and any prompts, records, streams, observers or samplers unique to it.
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

Compose values by value, with no authoring macros or plugin-local catalog
shorthands. The SDK's protocol-backed values preserve typed lists, Cartesian
sweeps and exact unsigned integers:

```rust
let voltage = Parameter::number("ac_voltage_v", "AC RMS Voltage")
    .unit("V").default(230.0).range(0.0..=300.0);
let samples = Parameter::count("samples", "Samples").default(100_u64);
let loads = Parameter::sweep("load_ohm", "Load Resistance", [80.0, 100.0]);
let ladder = Parameter::numbers("steps", "Steps", [100.0, 50.0]).items(1..=16);
```

Documents are plain structs in `dokime::documents`, composed with struct literals:

```rust
use dokime::documents::{Document, Records, Section, TimeSeries, Trace, TraceAxis};

let current = Trace { axis: TraceAxis::Right, ..Trace::new(current) };
let rails = TimeSeries {
    label: "Supply Rails".into(),
    unit: "V".into(),
    columns: Some(6),
    traces: vec![Trace::new(voltage), current],
    ..Default::default()
};
let supply = Section { cards: vec![rails.into(), Records::default().into()], ..Section::new("Supply") };
let document = Document { sections: vec![supply], ..Document::new("Load Test") };
```

Pass a parameter builder directly to `Template::parameter`, or use `.build()` for
an array of canonical parameter messages. `Parameter::flag` declares a boolean.
IDs use `<plugin>.<suite>.<template>`; OBC deliberately has no aliases for retired
suites. Single- and three-phase templates take resistance and reactance, test
conversion efficiency and power factor, and share the Measurement sampler.
Balanced three-phase readings expose per-phase RMS values and total input/DC power.
Benchmark templates isolate streams, plots, heavy observers and exact values.

## Python

Import authoring values from `dokime_sdk.templates`. A template declares its inputs
and evidence in three slots: `parameters` names one `Parameters` class, `streams`
lists observer classes and qualified streams, and `records` lists the records its
handlers write. Keep execution resources on the template instance and close them
explicitly in cleanup. Keep unique evidence definitions with the owning template and
share only definitions used by several templates.

```python
from dokime_sdk.templates import Context, Parameter, Parameters, TestTemplate, record, step

FAULT = record(int, identifier="fault", label="Fault")


class LoadParameters(Parameters):
    ac_voltage_v = Parameter.number("AC RMS Voltage", unit="V", default=230.0, min=0.0, max=300.0)
    load_ohm = Parameter.sweep("Load Resistance", [80.0, 100.0], unit="Ω")


class LoadTestTemplate(TestTemplate):
    parameters = LoadParameters
    streams = (Measurement,)
    records = (FAULT,)

    @step("Apply Load")
    async def apply(self, ctx: Context) -> None:
        voltage = ctx.parameters(LoadParameters).ac_voltage_v
        await ctx.record(FAULT, 0)
```

`Parameter.unsigned_integer`, `flag` and `list` have the roles of Rust's `count`,
`flag` and `numbers`; a list is one case's ordered input, while a sweep expands
cases. A custom `@materialize` handler receives the same `Parameters` instance. List
every template record in the plugin's `records` too. Plugin start refuses a
`Parameter`, `Record`, `Stream` or observer class declared on the template body.
Documents compose `Trace`, the plot kinds (`TimeSeries`, `Xy`, `Contour`, ...),
`Summary`, `Records`, `Section` and `Document` from the same module, as in the
API Style example above; `Section(cards=[...])` takes plots and cards directly.
Declare operation payloads as `Model` classes from `dokime_sdk.operations`: a
`Request[Reply]` names its reply model and `Request[None]` replies with nothing. A
handler annotates its `Request` class and returns that reply. Call the plugin's own
operations typed, as in `await ctx.operation(Measure(channel=1))`; call operations
other plugins serve by identifier with a dict, which returns a dict.
Record, observer and stream rows take `Model` classes too; prefer them to hand-written
protobuf messages. Queries and subscriptions return the declared row type.
Do not redirect Python environments or require context managers.

## C#

Use `Dokime.Plugins.Parameters` and `Dokime.Documents`. Qualify names when they
collide with generated service names. Document values are records with init
properties that convert to canonical messages accepted by templates; no generated
protocol source is hand-edited.

```csharp
var voltage = Parameters.Number("ac_voltage_v", "AC RMS Voltage")
    .WithUnit("V").WithDefault(230.0).Range(0.0, 300.0);
var loads = Parameters.Sweep("load_ohm", "Load Resistance", new[] { 80.0, 100.0 });
var current = new Trace(supplyCurrent) { Axis = TraceAxis.Right };
var rails = new TimeSeries("Supply Rails") { Unit = "V", Columns = 6, Traces = [new Trace(supplyVoltage), current] };
var supply = new Section("Supply") { Cards = [rails, new Records()] };
```

`Count`, `Flag`, `Numbers` and `Items` preserve their Rust meanings. Use `ulong`
for exact counters. Execution resources belong to template initialization/cleanup;
plugin operations own only plugin-lived resources.

## C++

Include `dokime/dokime.hpp`. Parameters live in `dokime::authoring`; document
values are aggregates in `dokime::documents`, written with designated initializers
and converted to canonical messages. Pass built parameter messages to the template
definition and `dokime::documents::Document` values to its documents.
Keep execution benches behind their device interface and explicit cleanup.

```cpp
auto voltage = dokime::authoring::Parameter::number("ac_voltage_v", "AC RMS Voltage")
    .unit("V").default_value(230.0).range(0.0, 300.0).build();
auto loads = dokime::authoring::Parameter::sweep("load_ohm", "Load Resistance", {80.0, 100.0}).build();
using namespace dokime::documents;
const auto current = Trace{.y = supply_current, .axis = dokime::TRACE_AXIS_RIGHT};
const TimeSeries rails{.label = "Supply Rails", .traces = {Trace{.y = supply_voltage}, current}, .unit = "V", .columns = 6};
const Section supply{.label = "Supply", .cards = {rails, Records{}}};
```

`count`, `flag`, `numbers` and `items` mirror the other SDKs. Use `std::uint64_t`
for exact counters; avoid namespace/type renaming aliases.
