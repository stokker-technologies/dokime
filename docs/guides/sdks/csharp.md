---
title: C#
description: Set up the Dokime SDK for C#, and what is particular to it.
---

The [`Dokime`](https://www.nuget.org/packages/Dokime) package writes test plugins and drives a running host. It needs .NET 10.

## Start a Project

```sh
dokime plugin new my-project --lang csharp
cd my-project
mise trust
dokime plugin dev .
```

This creates a working project and opens it in the app. To use the package in a project you
already have, run `dotnet add package Dokime`.

## A Complete Test

Hold a load, sample the output and check that it stays in regulation, at three currents:

```csharp title="PowerSuite.cs"
using Dokime;
using Dokime.Documents;
using Dokime.Templates;

namespace MyProject.Plugin.Suites;

public sealed class Rail : Dokime.Templates.Stream<Rail>
{
  [Field("Output Voltage", Unit = "V")]
  public double Voltage { get; init; }
}

public sealed class RailObserver : Observer<Rail>
{
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(50);

  public override Task<Rail> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    Task.FromResult(new Rail { Voltage = 12.0 });
}

public sealed class LoadParameters : Parameters
{
  [Parameter("Load", Unit = "A", Sweep = new[] { 10.0, 20.0, 40.0 })]
  public double Load { get; init; }
}

public sealed class LoadTest : TestTemplate<LoadParameters>
{
  private static readonly TimeSeries Voltage = new("Rail") { Y = [Rail.Field(row => row.Voltage)] };
  private static readonly Section Output = new("Output") { Cards = [Voltage] };
  private static readonly Document Report = new("Load Test") { Sections = [Output] };

  public override IReadOnlyList<Observer> Observers => [new RailObserver()];
  public override Document ExecutionDocument => Report;

  [Step("Hold")]
  public async Task Hold(Context context)
  {
    await context.NoteAsync($"Holding {Parameters.Load} A");
    await context.SleepAsync(TimeSpan.FromSeconds(5));
  }

  [Criterion("Output in Regulation")]
  public async Task<Check> Regulated(Context context)
  {
    var voltage = await context.StatisticsAsync(Rail.Field(row => row.Voltage));
    return new Check("Lowest Voltage", voltage.Min) { Min = 11.88, Unit = "V" };
  }
}

public sealed class PowerSuite : Suite
{
  public override string Identifier => "my_project.power";
  public override IReadOnlyList<Type> Templates => [typeof(LoadTest)];
}
```

List the suite in the plugin:

```csharp
public sealed class ExamplePlugin : Dokime.Plugin
{
  public override IReadOnlyList<Type> Suites => [typeof(PowerSuite)];
}
```

## Good to Know

**Wait with `context.SleepAsync`.** It follows the test's clock, so Pause and Stop work. `Task.Delay` doesn't know about either.

**Two types are called `Context`.** Steps and criteria get the one from `Dokime.Templates`. Observers and operations get the one from
`Dokime.Operations`. If a file uses both, write the second in full, as the example does.

**Some names exist twice.** `Dokime.Templates.Stream<T>` and `Dokime.Templates.File` share their names with types in `System.IO`,
which every project imports by default. Write them in full if the compiler complains.

**An exception ends the step.** Its message is what the operator sees.

## Read On

- [Write Tests](../tests/parameters.md): one guide per task. Choose your language once, and every example follows.
- [Set Up a Plugin Project](../plugins/project.md): what the files are for.
- [C# Reference](../../reference/csharp.md): every name, sorted by purpose.
- Example: the [starter](../../../sdk/csharp/examples/Starter).
