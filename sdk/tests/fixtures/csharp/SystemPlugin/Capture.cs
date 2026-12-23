// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Templates;
using Context = Dokime.Templates.Context;
using Environment = System.Environment;
using File = System.IO.File;

// The Capture Scenarios Every SDK's Test Plugin Declares, So the Host Tests Hold All of Them to One Table of Results.
public sealed class CaptureSuite : Suite
{
  public override string Identifier => "thermal.capture";
  public override IReadOnlyList<Type> Templates =>
    [typeof(CopyTestTemplate), typeof(WindowTestTemplate), typeof(MirrorTestTemplate), typeof(WatchTestTemplate), typeof(InspectTestTemplate)];
}

public sealed class Device : Parameters
{
  [Parameter("Root Folder")]
  public string Root { get; init; } = "";
  [Parameter("Reports Folder")]
  public string Reports { get; init; } = "";
}

[Row("Captured", Package = "capture")]
public sealed class Captured : Record<Captured>
{
  [Field("Files")]
  public uint Files
  {
    get; init;
  }
  [Field("Bytes", Unit = "B")]
  public ulong Bytes
  {
    get; init;
  }
  [Field("Gaps")]
  public uint Gaps
  {
    get; init;
  }

  public static Captured From(CaptureResult result) => new()
  {
    Files = (uint)result.Artifacts.Count,
    Bytes = result.Artifacts.Aggregate(0UL, (sum, artifact) => sum + artifact.SizeBytes),
    Gaps = (uint)result.Gaps.Count,
  };
}

// What the Operator Finds at the Charger.
public sealed class Inspection : Prompt
{
  public override string Label => "Charger Inspection";
  [Parameter("Note")]
  public string Note { get; init; } = "";
  [Parameter("Supply Voltage", Unit = "V", Min = 0, Required = true)]
  public double? Supply
  {
    get; init;
  }
  [Parameter("Passed")]
  public bool Passed
  {
    get; init;
  }
}

[Row("Inspected", Package = "capture")]
public sealed class Inspected : Record<Inspected>
{
  [Field("Note")]
  public string Note { get; init; } = "";
  [Field("Supply Voltage", Unit = "V")]
  public double? Supply
  {
    get; init;
  }
  [Field("Passed")]
  public bool Passed
  {
    get; init;
  }
}

[Row("Trace", Package = "capture")]
public sealed class Trace : Dokime.Templates.Stream<Trace>
{
  [Field("New Bytes", Unit = "B")]
  public long Bytes
  {
    get; init;
  }
}

public sealed class DeviceLogObserver : TextObserver<DeviceLogObserver>
{
  internal static string Root => Environment.GetEnvironmentVariable("DOKIME_CAPTURE_DEVICE") ?? "/";
  public override Source Source => Source.Plugin(Root, include: ["device.log"]);
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(20);
  public override IReadOnlyDictionary<string, string> Patterns => new Dictionary<string, string> { ["error"] = @"ERROR (?<code>\d+)(?: (?<detail>\w+))?" };
}

// Counts the Bytes the Device Trace Gained.
public sealed class TraceObserver : BinaryObserver<Trace>
{
  public override Source Source => Source.Plugin($"{DeviceLogObserver.Root}/nested/trace.bin");
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(20);
  public override Task<Trace> SampleAsync(Dokime.Operations.Context context, byte[] data, CancellationToken cancellationToken = default) =>
    Task.FromResult(new Trace { Bytes = data.Length });
}

public sealed class CopyTestTemplate : TestTemplate<Device>
{
  public override IReadOnlyList<RecordType> Records => [typeof(Captured)];

  [Step("Copy")]
  public async Task Copy(Context context) =>
    await context.RecordAsync(Captured.From(await context.CopyAsync(Source.Plugin(Parameters.Root, include: ["**"]), "device")));
}

public sealed class WindowTestTemplate : TestTemplate<Device>
{
  private Capture? capture;
  public override IReadOnlyList<RecordType> Records => [typeof(Captured)];

  [Step("Start")]
  public async Task Start(Context context) =>
    capture = await context.StreamAsync(Source.Plugin(Parameters.Root, include: ["*.log"]), "window", intervalSetting: "capture_interval");

  [Step("Produce")]
  public async Task Produce(Context context)
  {
    // The Device Appends to Its Existing Log and Creates a New One Inside the Window.
    await File.AppendAllTextAsync($"{Parameters.Root}/device.log", "late\n");
    await File.AppendAllTextAsync($"{Parameters.Root}/fresh.log", "fresh\n");
  }

  [Step("Stop")]
  public async Task Stop(Context context) => await context.RecordAsync(Captured.From(await capture!.StopAsync(context)));
}

public sealed class MirrorTestTemplate : TestTemplate<Device>
{
  private Capture? capture;
  public override IReadOnlyList<RecordType> Records => [typeof(Captured)];

  // Only the Initial Pass and the Final Pass at Stop Run Within the Hour.
  [Step("Start")]
  public async Task Start(Context context) =>
    capture = await context.MirrorAsync(Source.Plugin(Parameters.Reports, include: ["*.txt"], newest: true), "mirror", TimeSpan.FromHours(1));

  [Step("Rewrite")]
  public Task Rewrite(Context context) => File.WriteAllTextAsync($"{Parameters.Reports}/b.txt", "b22\n");

  [Step("Stop")]
  public async Task Stop(Context context) => await context.RecordAsync(Captured.From(await capture!.StopAsync(context)));
}

public sealed class WatchTestTemplate : TestTemplate<Device>
{
  private static readonly TimeSpan Pause = TimeSpan.FromMilliseconds(20);
  public override IReadOnlyList<Observer> Observers => [new DeviceLogObserver(), new TraceObserver()];

  [Step("Watch")]
  public async Task Watch(Context context)
  {
    // Each Observer's Follow Starts at Its File's End on Its First Sample, So the Device Writes Only After One.
    while (await context.Samples(DeviceLogObserver.Stream).CountAsync() == 0 || await context.Samples<Trace>().CountAsync() == 0)
      await context.SleepAsync(Pause);
    await File.AppendAllTextAsync($"{Parameters.Root}/device.log", "ERROR 42\nINFO ready\n");
    await using (var trace = new FileStream($"{Parameters.Root}/nested/trace.bin", FileMode.Append))
      await trace.WriteAsync(new byte[] { 3, 4, 5, 6 });
    while (await context.Records(DeviceLogObserver.Matches).CountAsync() == 0 || (await context.StatisticsAsync(Trace.Field(row => row.Bytes))).Sum < 4)
      await context.SleepAsync(Pause);
  }
}

public sealed class InspectTestTemplate : TestTemplate<Device>
{
  public override IReadOnlyList<RecordType> Records => [typeof(Inspected)];

  [Step("Inspect")]
  public async Task Inspect(Context context)
  {
    var found = await context.PromptAsync(new Inspection { Note = "Cable 2" }, "Look at the Indicator");
    await context.NoteAsync($"{found.Note} Inspected");
    await context.ArtifactAsync("scope/burst.txt", "burst\n"u8.ToArray(), caption: "Load Step at 5 A");
    await context.RecordAsync(new Inspected { Note = found.Note, Supply = found.Supply, Passed = found.Passed });
  }
}
