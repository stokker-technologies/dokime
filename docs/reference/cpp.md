---
title: C++ API
description: The names a C++ plugin or client uses, and where to read about each.
---

The C++20 SDK, sorted by what you want to do. [Set Up C++](../guides/sdks/cpp.md) has a complete test to start from.

You declare things with structs and designated initializers. State the fields you need, in the order they are declared. Handlers are
ordinary functions that block until they are done.

| Header | Holds | Link |
| --- | --- | --- |
| `dokime/plugin.hpp` | Plugins, tests and operations | `Dokime::Plugin` |
| `dokime/documents.hpp` | Plots and documents | `Dokime::Plugin` |
| `dokime/client.hpp` | Connecting and running tests, and `serve()` | `Dokime::Client` |
| `dokime/testing.hpp` | A host for tests | `Dokime::Testing` |

## Plugin

| Name | What it is |
| --- | --- |
| `Plugin::from<T>(version, contents)` | The plugin. `serve()` runs it |
| `PluginContents` | `label`, `description`, `tags`, `attributes`, `suites`, `lanes`, `operations`, `settings`, `resources`, `secrets`, `failure`, `traceability` |
| `Suite::from<T>(label, options)` | A group of tests: `identifier`, `templates` |
| `initialize(ctx)`, `finalize(ctx)` | Override them to act when the plugin starts and stops |

## Test

These come from `dokime::templates`.

| Name | What it is |
| --- | --- |
| `TestTemplate` | Derive a test from it. One object lives for the whole run, so its members hold your state |
| `Template::from<T>(label, options)` | Declares it: `identifier`, `execution_document`, `cycle_document`, `steps`, `criteria`, `observers`, `records`, `streams` |
| `Step::method<&T::hold>(label, options)` | A step. Options: `identifier`, `policy`, `replay_safe`, `repeatable`, `arguments` |
| `Criterion::method<&T::judge>(label)` | [A criterion](../guides/tests/criteria.md). Its method returns a `bool`, a `Check` or a `std::vector<Check>` |
| `Check` | A judged value: `label`, `value`, `min`, `max`, `equals`, `unit` |
| `initialize(ctx)`, `cleanup(ctx)` | Found by name. Run before the first step, and at the end whatever happened |
| `Case materialize()` | [Chooses steps from the parameters](../guides/tests/parameters.md#choose-steps-from-the-parameters) |

## Parameters and Prompts

| Name | What it is |
| --- | --- |
| A struct with `definition()` | [Parameters](../guides/tests/parameters.md). The initial values are the defaults. Name the test's member `parameters` |
| `Parameter::of<&P::load>(label, options)` | One of them: `unit`, `sweep`, `choices`, `min`, `max`, `min_items`, `max_items`, `media_types`, `required` |
| `parameter(&P::load)` | The parameter in a document, for plots and tiles |
| `dokime::File::shipped(path)` | A file that comes with the plugin |
| A struct whose `definition()` returns a `Prompt` | [A form](../guides/tests/prompts.md): `label`, `fields` |
| `PromptCancelled` | Thrown when the operator cancels |

## Data

| Name | What it is |
| --- | --- |
| `Stream<T>`, `Record<T>` | Derive [sampled values or events](../guides/tests/measurements.md) from them |
| `Row`, `Field::of<&Rail::voltage>(label, {.unit})` | What `definition()` returns. List every member; one that is missing is refused |
| `Rail::field(&Rail::voltage)` | The field, for plots and summaries |
| `Rail::named(label, identifier)` | Another stream with the same fields |
| `Observer::from<T>(options)` | Samples in the background: `streams`, `interval`, `interval_setting`, `records`, `strict` |
| `sample(ctx)` | The observer's method. Returns a row, or a `std::tuple` for several streams |
| `sample(ctx, window)` | Returns exactly `window.count` rows, for fast streams |
| `TextObserver<T>`, `BinaryObserver` | [Follow files](../guides/tests/files-and-logs.md#search-a-log): `source()`, and `patterns()` for text |

In a tuple, `std::optional<Rail>` may leave a stream out, and `std::vector<Rail>` returns any number of rows.

A comparison such as `voltage > 0.5` builds a filter for the host. Used in an `if`, it doesn't compile.

## Context of a Test

Steps, criteria, `initialize` and `cleanup` receive `dokime::templates::Context`.

| Call | What it does |
| --- | --- |
| `ctx.record(row)` | Writes a record |
| `ctx.sample(rows, {.interval, .start})` | Writes many samples at once |
| `ctx.statistics(field, step)` | Minimum, maximum, mean and more |
| `ctx.records<T>(step)` | The records so far: `read()`, `last()`, `count()` |
| `ctx.samples<T>(step).count()` | The number of samples |
| `ctx.prompt(question, choices)` | Asks for one of the choices |
| `ctx.prompt(form, description)` | Opens a form and returns it as submitted |
| `ctx.note(text)`, `ctx.log(text, severity)` | Adds a note, or a log line |
| `ctx.artifact(name, content, {.caption})` | Attaches a path or bytes |
| `ctx.copy`, `ctx.stream`, `ctx.mirror` | [Capture files](../guides/tests/files-and-logs.md) from a `Source` |
| `ctx.document(part, section)` | Adds a card or a section to the document |
| `ctx.progress(completed, total, label)` | Shows a progress bar |
| `ctx.traceability(identifier, value)` | Says what was tested |
| `ctx.sleep(duration)`, `ctx.now()` | The test's clock |
| `ctx.termination()` | In `cleanup`: how the run ended |

A summary's `sum()` holds 64 bits and throws `std::overflow_error` beyond that.

## Operations

These come from `dokime::operations`. Operations and observers receive its `Context`.

| Name | What it is |
| --- | --- |
| `OperationValue<Request, Reply>` | [An operation](../guides/plugins/operations.md): `identifier`, `visibility`, `handler`, `policy`, `replay_safe`, `lane` |
| `OperationPolicy`, `RetryPolicy` | Time limits and retries |
| `Lane::serial(name)`, `Lane::concurrent(name, limit)` | Limits how many run at once. List it in the plugin's `lanes` |
| `Resource` | [A connection](../guides/plugins/connect-devices.md): `open(ctx)`, `close()`. List it with `PluginResource::of<T>()` |
| `Settings` | [Settings](../guides/plugins/settings-and-secrets.md): derive a class and list it with `PluginSettings::of<T>()` |
| `Secret` | A password: `label`, `identifier` |
| `ctx.operation(value)(request)` | Calls an operation. `ctx.operation(name, dokime::json(text))` calls one by name |
| `ctx.resource<T>()`, `ctx.settings<T>()`, `ctx.secret(value)` | Reads them |
| `harmos::OperationError` | A failed call, with its kind, message and advice |

Handlers run on their own threads, so protect data they share.

## Client

[Run Tests From a Script](../guides/automation/scripts.md) shows these in use.

| Call | What it does |
| --- | --- |
| `dokime::connect({.remote})` | Connects to a host, by default the one in `DOKIME_REMOTE` |
| `client.run<T>(parameters, answers)`, `run_all<T>` | Runs one case, or several |
| `client.plugins().register_plugin(plugin)` | Serves a plugin from this program |
| `client.cases().create<T>({..})` | Creates cases. Without parameters, the defaults and sweeps |
| `client.cycle(label)`, `cycle.execution(test_case)` | Creates a cycle and a run |
| `execution.run()`, `watch()` | Follows a run. Call `next()` for each update |
| `execution.start()`, `stop()`, `seal()`, `outcome()` | Controls it and returns the result |
| `execution.records<T>()`, `samples<T>()` | `read()`, `pages()`, `count()`, `last()` |
| `client.on_prompt(handler)` | Answers prompts |
| `cycle.seal()`, `cycle.evidence()` | Closes the cycle, and returns `evidence.zip` as bytes |
| `client.close()` | Ends the connection and reports a failed prompt handler |

## Tests of Your Plugin

`dokime::testing::TestHost` starts an empty host for one test and deletes it afterwards. On Linux, start it from the thread that runs
the test, because the host ends with that thread. See [Test Your Plugin](../guides/tests/testing.md).
