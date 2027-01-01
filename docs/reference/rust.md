---
title: Rust API
description: The names a Rust plugin or client uses, and where to read about each.
---

The `dokime` crate, sorted by what you want to do. [docs.rs](https://docs.rs/dokime) has the full signatures, and
[Set Up Rust](../guides/sdks/rust.md) a complete test to start from.

Every declaration is a struct with public fields. State the fields you need and take the rest from a constructor:

```rust
Check { min: Some(11.88.into()), unit: "V".into(), ..Check::new("Lowest Voltage", voltage.min) }
```

## Plugin

| Name | What it is |
| --- | --- |
| `Plugin::of::<T>(version)` | The plugin, named after the type `T`. `run()` serves it |
| `Suite::of::<T>()` | A group of tests: `identifier`, `label`, `templates` |
| `Plugin { state: State::new(value), .. }` | Data every handler can read with `ctx.plugin::<T>()?` |
| `Lifecycle::new(async \|ctx\| ..)` | For `initialize` and `finalize`: runs when the plugin starts and stops |
| `Plugin { failure, traceability, .. }` | Turns your own errors into failures, and describes the bench |

## Test

These come from `dokime::templates`.

| Name | What it is |
| --- | --- |
| `Template::of::<T>()` | One test. Fields: `parameters`, `observers`, `streams`, `records`, `steps`, `criteria`, `initialize`, `cleanup`, `materialize`, `execution_document`, `cycle_document` |
| `Step::new(label, handler)` | A step. Also `identifier`, `policy`, `repeatable`, `replay_safe` |
| `Step::with_arguments(label, handler, value)` | A step whose handler takes one more argument |
| `Criterion::new(label, handler)` | [A criterion](../guides/tests/criteria.md). Its handler returns a `bool`, a `Check` or a `Vec<Check>` |
| `Check::new(label, value)` | A judged value: `min`, `max`, `equals`, `unit` |
| `Handler::new(handler)` | Wraps the function for `initialize` and `cleanup` |
| `Materializer::new(\|parameters\| Ok(Case { .. }))` | [Chooses steps from the parameters](../guides/tests/parameters.md#choose-steps-from-the-parameters) |

Steps and criteria take their identifier from the function's name. A closure has none, so state one.

## Parameters and Prompts

| Name | What it is |
| --- | --- |
| `#[derive(dokime::Parameters)]` | [Parameters](../guides/tests/parameters.md). On a field: `label`, `unit`, `default` or `sweep`, `choices`, `min`, `max`, `min_items`, `max_items`, `media_types` |
| `#[dokime(flatten)]` | Includes the parameters of another struct |
| `TemplateParameters::of::<P>()` | Gives them to a template |
| `LoadParameters::load()` | The parameter in a document, for plots and tiles |
| `File` | A file parameter. `default = "assets/profile.csv"` names a file that comes with the plugin |
| `#[derive(dokime::Prompt)]` | [A form](../guides/tests/prompts.md). On an `Option` field, `required` asks for an answer |
| `PROMPT_CANCELLED` | The code of the error when the operator cancels |

## Data

| Name | What it is |
| --- | --- |
| `#[derive(dokime::Stream)]`, `#[derive(dokime::Record)]` | [Sampled values, or events](../guides/tests/measurements.md). On the struct: `package`, `identifier`, `label`. On a field: `label`, `unit` |
| `Rail::voltage()` | The field, for plots and summaries |
| `Rail::stream()`, `Trip::record()` | The stream or record itself |
| `Rail::named(label, identifier)` | Another stream with the same fields. `.field(Rail::voltage())` gives its field |
| `Schedule` | How an observer samples: `INTERVAL`, `INTERVAL_SETTING`, `STRICT`, `records()`, `close()` |
| `Observer` | Reads one sample: `type Streams`, `sample(&mut self, ctx)` |
| `WindowObserver` | Returns many rows per call: `sample(&mut self, ctx, window)` |
| `TextObserver`, `BinaryObserver` | [Follow files](../guides/tests/files-and-logs.md#search-a-log): `source()`, and `PATTERNS` for text |
| `ObserverType::of`, `window`, `text`, `binary` | Lists an observer of that kind, as in `ObserverType::of::<RailObserver>()` |
| `ObserverType::named(streams, create)` | Lists one that you build yourself, for named streams |
| `TemplateStream::external(identifier)` | A stream of another plugin |

An observer's `Streams` is one struct, or a tuple for several streams. In a tuple, `Option<T>` may leave a stream out, and `Vec<T>`
returns any number of rows.

## Context of a Test

Steps, criteria, `initialize` and `cleanup` receive `dokime::templates::Context`.

| Call | What it does |
| --- | --- |
| `ctx.parameters::<P>()?` | The parameters |
| `ctx.set(value)`, `ctx.get::<T>()?` | Keeps a value for the rest of the run |
| `ctx.record(row).await?` | Writes a record. `record_as(&named, row)` for a named one |
| `ctx.sample(stream, &rows, SampleTimes { .. }).await?` | Writes many samples at once |
| `ctx.statistics(field).read().await?` | Minimum, maximum, mean and more |
| `ctx.records(record).read()`, `.last()`, `.last_or_none()`, `.count()` | The records so far |
| `ctx.samples(stream).count().await?` | The number of samples |
| `.step("hold")` or `.step(Self::hold)` | Added to the three above: only what this step produced |
| `ctx.ask(question, &choices).await?` | Asks for one of the choices |
| `ctx.prompt(form, description).await?` | Opens a form and returns it as submitted |
| `ctx.note(text)`, `ctx.log(severity, text)` | Adds a note, or a log line |
| `ctx.artifact(ArtifactFile::new(name, content))` | Attaches a file. Also `caption`, `mime` |
| `ctx.copy`, `ctx.stream`, `ctx.mirror` | [Capture files](../guides/tests/files-and-logs.md) from a `Source` |
| `ctx.document(part, section)` | Adds a card or a section to the document |
| `ctx.progress(completed, total, label)` | Shows a progress bar |
| `ctx.traceability(identifier, value)` | Says what was tested |
| `ctx.sleep(duration)`, `ctx.now()` | The test's clock |
| `ctx.termination()` | In `cleanup`: how the run ended |

## Operations

These come from `dokime::operations`. Operations and observers receive its `Context`.

| Name | What it is |
| --- | --- |
| `Operation::new(identifier, visibility, handler)` | [An operation](../guides/plugins/operations.md). Also `policy`, `lane`, `replay_safe` |
| `#[derive(dokime::Message)]` | A request or reply with several fields. `bool`, `i64`, `f64` and `String` work without one |
| `OperationPolicy`, `RetryPolicy` | Time limits and retries |
| `Lane::serial(name)`, `Lane::concurrent(name, limit)` | Limits how many run at once. List it in the plugin's `lanes` |
| `Resource` | [A connection](../guides/plugins/connect-devices.md): `open(ctx)`, `close()`. List it with `PluginResource::of::<T>()` |
| `Setting`, `SettingKind` | [A setting](../guides/plugins/settings-and-secrets.md): `Flag`, `Integer`, `Number`, `Text`, `Duration` |
| `Secret::new(label, identifier)` | A password |
| `ctx.operation(request).await?` | Calls an operation. `untyped(identifier, json!({..}))` calls one by name |
| `ctx.resource::<T>()`, `ctx.setting::<T>(name)`, `ctx.secret(&TOKEN)` | Reads them |
| `ctx.state()?` | A value the host keeps for the plugin. Call `get` before `put`; `put` is refused if it changed in between |

## Client

These come from `dokime::client`. [Run Tests From a Script](../guides/automation/scripts.md) shows them in use.

| Call | What it does |
| --- | --- |
| `connect()` | Connects to the host in `DOKIME_REMOTE`. `connect_with(ConnectionSettings { .. })` names another |
| `client.run::<T>(parameters)`, `run_all::<T>([..])` | Runs one case, or several |
| `run_with`, `run_all_with` | The same, with `RunOptions { answers }` |
| `client.plugins().register(plugin)` | Serves a plugin from this program |
| `client.cases().create::<T>([..])` | Creates cases. `[()]` uses the defaults and sweeps |
| `client.cycle(label)`, `cycle.execution(&case)` | Creates a cycle and a run |
| `execution.run()`, `watch()` | Follows a run. Call `next()` for each update |
| `execution.start()`, `stop()`, `seal()`, `outcome()` | Controls it and returns the result |
| `execution.records(..)`, `execution.samples(..)` | `read()`, `count()`, `last()`, `follow()` |
| `execution.on_record(..)`, `execution.on_sample(..)` | Calls you for each new row |
| `cycle.seal()`, `cycle.save(folder)` | Closes the cycle, and writes `report.html` and `evidence.zip` |

Calls that change something also exist with `_with`, which takes a request identity. Repeating a call with the same identity has no
second effect, so a script can safely try again.

## Tests of Your Plugin

`dokime::testing::Harness` runs a template in memory with a clock it controls. It can't call operations of other plugins. See
[Test Your Plugin](../guides/tests/testing.md).
