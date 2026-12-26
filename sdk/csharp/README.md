# Dokime C# SDK

Author Dokime plugins with `Dokime.Plugin` and drive a running Dokime host with
`Dokime.Client` on .NET 10. The [starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/csharp/examples/Starter)
holds a plugin, a client and description tests that run without a host.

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
using Dokime.Documents;
using Dokime.Templates;

public sealed class ExamplePlugin : Dokime.Plugin
{
  public override IReadOnlyList<Type> Suites => [typeof(PowerSuite)];
}

public sealed class PowerSuite : Dokime.Suite
{
  public override IReadOnlyList<Type> Templates => [typeof(LoadTestTemplate)];
}

public sealed class Rail : Dokime.Templates.Stream<Rail>
{
  [Field("Output Voltage", Unit = "V")]
  public double Voltage { get; init; }
}

public sealed class LoadPoint : Record<LoadPoint>
{
  [Field("Load", Unit = "A")]
  public double Load { get; init; }
}

public sealed class RailObserver : Observer<Rail>
{
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(50);

  public override Task<Rail> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    Task.FromResult(new Rail { Voltage = 11.98 });
}

public sealed class LoadParameters : Parameters
{
  [Parameter("Loads", Unit = "A")]
  public IReadOnlyList<double> Loads { get; init; } = [0.0, 1.0];

  [Parameter("Minimum Voltage", Unit = "V", Min = 0)]
  public double Minimum { get; init; } = 11.4;
}

public sealed class LoadTestTemplate : TestTemplate<LoadParameters>
{
  private static readonly TimeSeries Voltage = new("Rail") { Y = [Rail.Field(row => row.Voltage)], Markers = [typeof(LoadPoint)] };
  private static readonly Section Supply = new("Supply") { Cards = [Voltage, new Records()] };
  private static readonly Document Report = new("Load Report") { Sections = [Supply] };

  public override IReadOnlyList<Observer> Observers => [new RailObserver()];
  public override IReadOnlyList<RecordType> Records => [typeof(LoadPoint)];
  public override Document ExecutionDocument => Report;
  public override Document CycleDocument => Report;

  [Step("Sweep Load")]
  public async Task Sweep(Context context)
  {
    foreach (var load in Parameters.Loads)
      await context.RecordAsync(new LoadPoint { Load = load });
  }

  [Criterion("Voltage Within Limit")]
  public async Task<Check> WithinLimit(Context context)
  {
    var voltage = await context.StatisticsAsync(Rail.Field(row => row.Voltage), step: Sweep);
    return new Check("Lowest Voltage", voltage.Min) { Min = Parameters.Minimum, Unit = "V" };
  }
}
```

The class is the stream, the record or the parameters. Its name gives the identifier,
so `LoadPoint` is stored as `example.load_point`; `[Row("Load Point", Identifier = "point")]`
states another label or identifier. Each field states its label and unit once, and plots,
tiles and tables read them. A label on the plot itself wins.

- **Several streams with the same fields**: `Rail.Named("Channel 2", "channel_2")` returns
  a stream to pass to an observer, whose `Streams` property says which ones it writes.
- **Fields**: `double?` and other nullable properties may be left out, and lists hold
  several values. A stream sampled on its own takes neither, and one a step writes takes no lists.
- **Expressions**: compare a field to filter, as in `Rail.Field(row => row.Voltage) > 12.0`, and
  align it with a record with `.At(typeof(LoadPoint), TimeSpan.FromSeconds(0.5))`.
- **Observers**: list them on the template in a property that creates each one. Every sampling
  period gets a fresh instance, closed with `CloseAsync`. A template that lists an observer
  captures its streams and may read its records. `Streams` lists only other data. For a fast
  stream derive from `WindowObserver<T>` and return a whole window of rows. A failed sample
  stays a gap while sampling goes on, unless `Strict` ends the execution.
- **Several streams from one read**: derive from `Observer<(Rail, Heatsink)>` and return both rows
  together. `Rail?` leaves a stream out of some samples, and `IReadOnlyList<Rail>` returns any
  number of rows.
- **Samples a step reads at once**, such as an oscilloscope trace: list the stream in `Streams` and leave it
  without an observer, then write `await context.SampleAsync(rows, interval: TimeSpan.FromMicroseconds(1))`.
  `start` is the first row's time. Without it the last row lands now, or the first follows the stream's
  last sample if that is later; a `start` before that sample is refused. A long call is sent in parts, so
  one that is cut short keeps the samples already accepted, and a retried step adds its samples after
  those of the failed attempt. A run that ends without a row in such a stream logs a warning that names
  it. `TimeSpan` and `DateTimeOffset` count in steps of 100 ns.
- **Files a device writes**: `await context.CopyAsync(Source.Plugin("/etc/device/config.toml"), "config.toml")` takes
  files once. `StreamAsync` appends each file's new bytes to one growing artifact, and `MirrorAsync` copies every new
  or changed file whole, keeping its latest version. Both run every second unless `interval` or a plugin duration
  setting named by `intervalSetting` says otherwise, until `await capture.StopAsync(context)` in any later handler or
  the end of the execution. The result holds the artifacts, and the gaps with where a file stopped continuing and why.
  `Source.Host`, `Source.Ftp` and `Source.Ssh` read elsewhere. `include`, `exclude` and `newest` select files under a path;
  without `include` it is one file.
- **Text and binary observers**: derive from `TextObserver<T>` to search every complete line that files gain, as below.
  Each hit writes a `LogMatch` with its `Pattern`, `File`, `Line` and named `Groups`, read back with
  `context.Records(DeviceLog.Matches)`, and the stream counts the hits. A plugin with a pattern that does not compile is
  refused when it loads. Override `SampleAsync(context, lines)` to handle the lines another way. A `BinaryObserver<T>`
  receives the new bytes of one file.

  ```csharp
  public sealed class DeviceLog : TextObserver<DeviceLog>
  {
    public override Source Source => Source.Plugin("/var/log/device", include: ["*.log"]);
    public override IReadOnlyDictionary<string, string> Patterns =>
      new Dictionary<string, string> { ["error"] = @"ERROR (?<code>\d+)" };
  }
  ```

- **Statistics**: `StatisticsAsync` takes a declared field and returns numbers of its type, so a `ulong` counter
  stays exact, and `Sum` is `Int128` or `UInt128` for whole numbers; the mean, deviation, median and
  percentiles are `double`. A field without values is refused; `await context.Samples<Rail>().CountAsync()` answers
  whether there are any. Anything calculated from a field has no statistics.
- **Parameters**: a property's initializer is its default. A `required` property has none, and
  a nullable one may be left out. `Sweep = new[] { 12.0, 24.0 }` expands into one case per value.
  A file shipped with the plugin is `File.Shipped("assets/project.xml")`.
- **Checks**: a criterion returns a `Task<bool>`, a `Task<Check>` or a `Task<Check[]>`. A check takes
  `Min` and `Max`, or `EqualTo` as in `new Check("Firmware", version) { EqualTo = "1.4.2" }`. Dokime judges
  each one and shows its value beside its limits in the app and the report; the criterion passes when every
  check does. Limits are inclusive, numbers compare exactly and a value that is not a number fails. An empty
  list, or a check without a limit, is an error, as is a criterion that throws.
- **Cases**: a case runs every declared step and criterion in order. When the parameters decide
  what runs, override `Materialize` and return the `Case`; whatever it leaves out stays as declared.

```csharp
public sealed class ChannelsTestTemplate : TestTemplate<ChannelsParameters>
{
  public override Case Materialize() => new()
  {
    Steps = [.. Parameters.Channels.Select(channel =>
      new Step($"Channel {channel}", Measure) { Identifier = $"channel_{channel}", Arguments = new() { ["channel"] = channel } })]
  };

  [Step("Measure")]
  public async Task Measure(Context context, long channel) { ... }
}
```

`Materialize` runs again when the case does, so build the case from the parameters alone.
`step:` reads one step's evidence: `context.Records<Reading>(step: Measure)` when a single step
runs the method, or `step: "channel_2"` by identifier. A method several steps run is refused, and
the message lists their identifiers. On a client's execution, pass the identifier.

Create one case per parameters value from a client:

```csharp
var cases = await client.Cases.CreateAsync<LoadTestTemplate>([new LoadParameters { Minimum = 11.4 }, new LoadParameters { Minimum = 11.8 }]);
```

Each template can declare one optional document per scope. The execution document
shows one run. The cycle document covers all runs of the template in the cycle,
or just the selected case's runs. Plots draw a trace per run and summaries show
a row per run. Reuse the same document for both scopes to share the layout.
Use `await context.DocumentAsync(part, section: "supply")` to extend the execution document.

Plugin lifecycle overrides `InitializeAsync` and `FinalizeAsync` receive
`Dokime.Operations.Context`. The SDK registers protected plugin initialize and
finalize operations with empty payloads. Template lifecycle methods retain their
execution context. Plugin operations and observers also write records with
`context.RecordAsync`; outside an execution a record reaches every execution capturing then.

`await context.ArtifactAsync("scope/burst-01.png", new FileInfo("burst-01.png"), caption: "Load Step at 5 A")` attaches a
file, which is sent in parts, so its size does not matter; a byte array works too. The folder comes from the name, and
the type from its extension unless `mime` states it. The caption shows beside the file in the app and the report.
`await context.NoteAsync("Cable 2 Replaced")` adds a note to the execution.

`await context.PromptAsync("Is the Door Closed?", ["Yes", "No"])` asks a question and returns the choice. A form
derives from `Prompt` and declares its fields like parameters:

```csharp
public sealed class Inspection : Prompt
{
  public override string Label => "Charger Inspection";
  [Parameter("Note")]
  public string Note { get; init; } = "";
  [Parameter("Supply Voltage", Unit = "V", Required = true)]
  public double? Supply { get; init; }
}

var inspection = await context.PromptAsync(new Inspection { Note = previous }, "Look at the Indicator");
```

It opens with the values given and returns the values submitted. A nullable field may stay blank unless it is
`Required`. Dokime adds Submit and Cancel, and choices take the place of Submit. Cancelling throws
`PromptCancelledException`, which fails the step without another attempt unless it is caught.

## Run and Test a Template in One Call

```csharp
using Dokime.Testing;

await using var host = await TestHost.StartAsync();
await host.Client.Plugins.RegisterAsync(new PsuPlugin());
var answers = new Answers
{
  ["Is the Door Closed?"] = "Yes",
  ["Look at the Indicator"] = new PromptAnswer(Values: new Dictionary<string, object?> { ["passed"] = true })
};
var run = await host.Client.RunAsync<LoadSweepTestTemplate>(new SweepParameters { Nominal = 12.0 }, answers);
var outcome = await run.OutcomeAsync();
var points = await run.Records<LoadPoint>().ReadAsync();
```

`TestHost` starts the installed `dokime` command as an empty host with a temporary folder and credentials of its own, and
deletes both when it is disposed. `RunAsync` creates one case, runs it in a cycle of its own, seals both and returns the
sealed execution; read it before the host is disposed. A template whose sweeps make several cases needs `RunAllAsync`,
which returns one execution per case.

`Answers` replies to prompts by their text or label. A field left out keeps what the step prefilled.
`new Answers(question => ...)` takes a function for every prompt it does not name. A prompt without an answer stops the
run and throws, and so does a name no prompt asked.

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
`context.Resource<T>()` and `context.Settings<T>()`. A credential is a value, `new Secret("Remote API
Token", "api_token")`, listed in `Secrets` and read with `context.SecretAsync(Token)`. The host enforces each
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
