# Dokime C# SDK

Author Dokime plugins with `Dokime.Plugin` and drive a running Dokime host with
`Dokime.Client` on .NET 10. The [starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/csharp/examples/Starter)
holds a plugin, a client and description tests that run without a host. Its plugin
owns the records its templates share.

## Install

Add the [package](https://www.nuget.org/packages/Dokime) to an existing project:

```sh
dotnet add package Dokime
```

Or create a project from the starter with the
[`dokime` command](https://github.com/stokker-technologies/dokime#install):

```sh
dokime plugin new my-project --lang csharp
```

## Quick Start

```sh
cd my-project
mise trust
dokime plugin dev .
```

## Plugin Declarations

The plugin class name supplies `Identifier` and `Label`. Override these properties
to customize them, and override `Description`, `Tags` and `Attributes` to add details.
The label cannot be blank.

```csharp
using Dokime.Templates;

public sealed class ExamplePlugin : Dokime.Plugin
{
  public static readonly Record<bool> Confirmation = new("confirmation", "Confirmation");
  public override IReadOnlyList<IRecord> Records => [Confirmation];
  public override IReadOnlyList<Type> Suites => [typeof(CaptureSuite)];
}

public sealed class CaptureSuite : Dokime.Suite
{
  public override IReadOnlyList<Type> Templates => [typeof(ConfirmationTestTemplate)];
}

public sealed class ConfirmationTestTemplate : TestTemplate
{
  private static readonly Dokime.Documents.Section Confirmation = new("Confirmation") { Cards = [new Dokime.Documents.Records()] };
  private static readonly Dokime.Document Report = new Dokime.Documents.Document("Confirmation Report") { Sections = [Confirmation] };
  public override Dokime.Document ExecutionDocument => Report;
  public override Dokime.Document CycleDocument => Report;

  [Step("Confirm")]
  public async Task Confirm(Context context)
  {
    var answer = await context.PromptAsync("Continue?", choices: ["Yes", "No"]);
    await context.RecordAsync(ExamplePlugin.Confirmation, answer == "Yes");
  }

  [Criterion("Confirmed")]
  public Task<bool> Confirmed(Context context) =>
    context.Records(ExamplePlugin.Confirmation, step: Confirm).LastAsync();
}
```

Each template can declare one optional document per scope. The execution document
shows one run. The cycle document covers all runs of the template in the cycle,
or just the selected case's runs. Plots draw a trace per run and summaries show
a row per run. Reuse the same document for both scopes to share the layout.
Use `await context.DocumentAsync(part, section: "confirmation")` to extend the execution document.

Plugin lifecycle overrides `InitializeAsync` and `FinalizeAsync` receive
`Dokime.Operations.Context`. The SDK registers protected plugin initialize and
finalize operations with empty payloads. Template lifecycle methods retain their
execution context. Shared records are declared through the plugin's `Records`.

## Operations and Failures

Use `await context.Operation("example.measure", new { channel = 1 })` for a JSON
operation. The host validates protobuf field names, schedules every call and
returns replies with default fields present. Catch `Harmos.OperationException`
for `Kind`, `Code`, `Message`, `Action`, `Operation` and `Retry` evidence.
Client calls and plugin handlers carry the same library exception, preserving the
full failure payload, causes and request identity in `Failure.Details`.
Override the plugin's `Failure` property with a mapper returning an
`OperationException` or `null` for library default handling.

Declare ordinary operation methods with `[Dokime.Operations.Operation(...)]`
and list their delegates in the plugin's `Operations`. Resources and settings
are classes listed in `Resources` and `Settings`; handlers read them through
`context.Resource<T>()` and `context.Settings<T>()`. The host enforces each
setting declaration's required flag, choices and bounds.

`NowAsync` and `SleepAsync` use the library clock. Generated product resources
exclude the duplicate clock facade and retain the library dependencies.

## Development

From `sdk/csharp` in a [checkout of this repository](https://github.com/stokker-technologies/dokime#contributing):

```sh
mise run build
mise run test
```

`mise run generate -- --language csharp` from the repository root regenerates
the frozen C# projection. Generated
output remains tracked. Use `mise run format` to format authored sources.
