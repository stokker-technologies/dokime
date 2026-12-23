// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Templates;

namespace Stories.Support;

public sealed class ExamplePlugin : Dokime.Plugin
{
  public override string Version => "0.1.0";
  public override IReadOnlyList<Type> Suites => [typeof(CaptureSuite)];
  public int Reads
  {
    get; set;
  }
  public int Cleanups
  {
    get; set;
  }
  public int Disposals
  {
    get; set;
  }
  public bool FailCleanup
  {
    get; set;
  }
}

public sealed class CaptureSuite : Suite
{
  public override string Identifier => "example.capture";
  public override IReadOnlyList<Type> Templates => [typeof(ConfirmationTestTemplate)];
}

public sealed class Confirmation : Record<Confirmation>
{
  [Field("Accepted")]
  public bool Accepted
  {
    get; init;
  }
}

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

public sealed class ConfirmationTestTemplate : TestTemplate, IAsyncDisposable
{
  private ExamplePlugin? plugin;
  public override IReadOnlyList<RecordType> Records => [typeof(Confirmation)];

  [Step("Confirm")]
  public async Task Confirm(Context context)
  {
    plugin = (ExamplePlugin)context.Plugin;
    plugin.Reads++;
    var answer = await context.PromptAsync("Continue?", ["Yes", "No"]);
    var inspection = await context.PromptAsync(new Inspection { Note = "Steady" }, "Look at the Indicator");
    await context.RecordAsync(new Confirmation { Accepted = answer == "Yes" && inspection is { Note: "Steady", Supply: 12.5, Passed: true } });
  }

  [Criterion("Confirmed")]
  public async Task<bool> Confirmed(Context context) => (await context.Records<Confirmation>(step: Confirm).LastAsync()).Accepted;

  public override Task CleanupAsync(Context context, CancellationToken cancellationToken = default)
  {
    plugin = (ExamplePlugin)context.Plugin;
    plugin.Cleanups++;
    if (plugin.FailCleanup)
      throw new InvalidOperationException("Fixture Cleanup Failure");
    return Task.CompletedTask;
  }

  public ValueTask DisposeAsync()
  {
    if (plugin is not null)
      plugin.Disposals++;
    return ValueTask.CompletedTask;
  }
}
