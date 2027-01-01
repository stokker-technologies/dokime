---
title: C# API
description: The names a C# plugin or client uses, and where to read about each.
---

The `Dokime` package, sorted by what you want to do. [Set Up C#](../guides/sdks/csharp.md) has a complete test to start from.

You declare things by deriving a class and overriding its properties. Handlers are `async` and return a `Task`.

## Plugin

| Name | What it is |
| --- | --- |
| `Plugin` | Derive your plugin from it. Override `Suites`, `Operations`, `Settings`, `Secrets`, `Resources`, `Lanes`, and to describe it `Label`, `Description`, `Tags`, `Attributes`, `Version` |
| `Suite` | A group of tests. Override `Templates` |
| `InitializeAsync`, `FinalizeAsync` | Run when the plugin starts and stops |
| `TraceabilityAsync` | Describes the bench, as a list of `TraceabilityEntry` |
| `Failure` | Turns your own exceptions into an `OperationException` |

## Test

These come from `Dokime.Templates`.

| Name | What it is |
| --- | --- |
| `TestTemplate`, `TestTemplate<TParameters>` | Derive a test from it. Override `Observers`, `Records`, `Streams`, `ExecutionDocument`, `CycleDocument` |
| `[Step(label)]` | A step. Also `Identifier`, `Policy`, `Repeatable`, `ReplaySafe` |
| `[Criterion(label)]` | [A criterion](../guides/tests/criteria.md). Returns a `Task` of `bool`, `Check` or `Check[]` |
| `new Check(label, value)` | A judged value: `Min`, `Max`, `EqualTo`, `Unit` |
| `InitializeAsync`, `CleanupAsync` | Run before the first step, and at the end whatever happened |
| `Materialize()` | [Chooses steps from the parameters](../guides/tests/parameters.md#choose-steps-from-the-parameters). Returns a `Case` of `new Step(label, handler)` |

`Policy` takes the name of a static `OperationPolicy` in the same class, as in `Policy = nameof(Patient)`.

## Parameters and Prompts

| Name | What it is |
| --- | --- |
| `Parameters` | Derive your [parameters](../guides/tests/parameters.md) from it |
| `[Parameter(label)]` | One of them: `Unit`, `Sweep`, `Choices`, `Min`, `Max`, `MinItems`, `MaxItems`, `MediaTypes`. The initial value is the default, and `required` means it has none |
| `LoadParameters.Field(row => row.Load)` | The parameter in a document, for plots and tiles |
| `File.Shipped(path)` | A file that comes with the plugin |
| `Prompt` | [A form](../guides/tests/prompts.md). Override `Label` and `Description`, and declare fields like parameters. `Required = true` asks for an answer to a nullable one |
| `PromptCancelledException` | Thrown when the operator cancels |

## Data

| Name | What it is |
| --- | --- |
| `Stream<T>`, `Record<T>` | Derive [sampled values or events](../guides/tests/measurements.md) from them |
| `[Field(label)]` | One value: `Unit` |
| `[Row(label)]` | On the class, to state its own label or `Identifier` |
| `Rail.Field(row => row.Voltage)` | The field, for plots and summaries |
| `Rail.Named(label, identifier)` | Another stream with the same fields |
| `Observer<T>` | Samples in the background: `SampleAsync`, `Interval`, `IntervalSetting`, `Strict`, `Records`, `Streams`, `CloseAsync` |
| `WindowObserver<T>` | Returns many rows per call |
| `TextObserver<T>`, `BinaryObserver<T>` | [Follow files](../guides/tests/files-and-logs.md#search-a-log): `Source`, and `Patterns` for text |

`Observer<(Rail, Heatsink)>` fills two streams from one read. `Rail?` may leave a stream out, and `IReadOnlyList<Rail>` returns any
number of rows.

## Context of a Test

Steps, criteria and `CleanupAsync` receive `Dokime.Templates.Context`. The parameters are in the property `Parameters`.

| Call | What it does |
| --- | --- |
| `RecordAsync(row)` | Writes a record |
| `SampleAsync(rows, interval:, start:)` | Writes many samples at once |
| `StatisticsAsync(field, step:)` | Minimum, maximum, mean and more |
| `Records<T>(step:)` | The records so far: `ReadAsync`, `LastAsync`, `CountAsync` |
| `Samples<T>(step:).CountAsync()` | The number of samples |
| `PromptAsync(question, choices)` | Asks for one of the choices |
| `PromptAsync(form, description)` | Opens a form and returns it as submitted |
| `NoteAsync(text)`, `LogAsync(message, severity)` | Adds a note, or a log line |
| `ArtifactAsync(name, content, caption:)` | Attaches a `FileInfo` or bytes |
| `CopyAsync`, `StreamAsync`, `MirrorAsync` | [Capture files](../guides/tests/files-and-logs.md) from a `Source` |
| `DocumentAsync(part, section:)` | Adds a card or a section to the document |
| `ProgressAsync(completed, total, label)` | Shows a progress bar |
| `TraceabilityAsync(identifier, value)` | Says what was tested |
| `SleepAsync(duration)`, `NowAsync()` | The test's clock |

`step:` takes the step's method, as in `step: Hold`, or its identifier.

## Operations

These come from `Dokime.Operations`. Operations and observers receive its `Context`.

| Name | What it is |
| --- | --- |
| `[Operation(identifier)]` | [An operation](../guides/plugins/operations.md). Also `Visibility`, `Lane`, `Policy`, `ReplaySafe` |
| `OperationPolicy`, `RetryPolicy` | Time limits and retries |
| `Lane` | Limits how many run at once. List it in the plugin's `Lanes` |
| `Resource` | [A connection](../guides/plugins/connect-devices.md): `OpenAsync`, `CloseAsync` |
| `Settings` | [Settings](../guides/plugins/settings-and-secrets.md): derive a class and list it in the plugin |
| `new Secret(label, identifier)` | A password |
| `context.Operation(identifier, request)` | Calls an operation |
| `context.Resource<T>()`, `Settings<T>()`, `SecretAsync(secret)` | Reads them |
| `Harmos.OperationException` | A failed call: `Kind`, `Code`, `Message`, `Action` |

## Client

[Run Tests From a Script](../guides/automation/scripts.md) shows these in use.

| Call | What it does |
| --- | --- |
| `Client.ConnectAsync(settings)` | Connects to a host, by default the one in `DOKIME_REMOTE` |
| `client.RunAsync<T>(parameters, answers)`, `RunAllAsync<T>` | Runs one case, or several |
| `client.Plugins.RegisterAsync(plugin)` | Serves a plugin from this program |
| `client.Cases.CreateAsync<T>([..])` | Creates cases. Without parameters, the defaults and sweeps |
| `client.CycleAsync(label)`, `cycle.ExecutionAsync(case)` | Creates a cycle and a run |
| `execution.RunAsync()`, `WatchAsync()` | Follows a run with `await foreach` |
| `execution.StartAsync`, `StopAsync`, `SealAsync`, `OutcomeAsync` | Controls it and returns the result |
| `execution.Records<T>()`, `Samples<T>()` | `ReadAsync`, `PagesAsync`, `CountAsync`, `LastAsync` |
| `cycle.SealAsync()`, `cycle.EvidenceAsync()` | Closes the cycle, and returns `evidence.zip` as bytes |

## Tests of Your Plugin

`Dokime.Testing.TestHost.StartAsync()` starts an empty host for one test and deletes it afterwards. See
[Test Your Plugin](../guides/tests/testing.md).
