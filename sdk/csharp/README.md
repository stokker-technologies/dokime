# Dokime C# SDK

**Prove it works, in C#.**
Write hardware tests for [Dokime](https://github.com/stokker-technologies/dokime) and run them on any host, on .NET 10.

[![NuGet](https://img.shields.io/nuget/v/Dokime)](https://www.nuget.org/packages/Dokime)

[Install](#install) · [Write a Test](#write-a-test) · [Guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/csharp.md) · [Docs](https://github.com/stokker-technologies/dokime/blob/dev/docs/index.md) · [Releases](https://github.com/stokker-technologies/dokime/releases)

## Install

```sh
dotnet add package Dokime
```

Or start from a working project with the [`dokime` command](https://github.com/stokker-technologies/dokime#install):

```sh
dokime plugin new my-project --lang csharp
cd my-project
mise trust
dokime plugin dev .   # try it on a throwaway host
```

## Write a Test

One file declares a stream, a step and a limit, then runs the test on a host.

```csharp
using Dokime;
using Dokime.Templates;

var client = await Client.ConnectAsync(); // DOKIME_REMOTE: a host address or .pair file
await client.Plugins.RegisterAsync(new Bench());
var run = await client.RunAsync<ThermalSoak>();
Console.WriteLine((await run.OutcomeAsync()).Status);
await client.CloseAsync();

public sealed class Temperature : Dokime.Templates.Stream<Temperature>
{
  [Field("Part", Unit = "°C")]
  public double Part { get; init; }
}

public sealed class Thermocouple : Observer<Temperature>
{
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(100);

  public override Task<Temperature> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    Task.FromResult(new Temperature { Part = 84.2 }); // read your instrument here
}

public sealed class ThermalSoak : TestTemplate
{
  public override IReadOnlyList<Observer> Observers => [new Thermocouple()];

  [Step("Soak")]
  public Task Soak(Context context) => context.SleepAsync(TimeSpan.FromSeconds(5));

  [Criterion("Stays Below Limit")]
  public async Task<Check> BelowLimit(Context context)
  {
    var part = await context.StatisticsAsync(Temperature.Field(row => row.Part), step: Soak);
    return new Check("Highest Temperature", part.Max) { Max = 95.0, Unit = "°C" };
  }
}

public sealed class Climate : Suite
{
  public override string Identifier => "bench.climate";
  public override IReadOnlyList<Type> Templates => [typeof(ThermalSoak)];
}

public sealed class Bench : Plugin
{
  public override IReadOnlyList<Type> Suites => [typeof(Climate)];
}
```

Set `DOKIME_REMOTE` to a running host, such as `http://127.0.0.1:7000`, and run it. The run, its samples and the checked
limit are stored there, and the desktop app shows them live. Without a host, `dokime server --endpoint 127.0.0.1:7000
--storage ./data` starts one.

A suite's identifier starts with its plugin's, as in `bench.climate`. In a test project, `TestHost.StartAsync()` from
`Dokime.Testing` starts an empty host and deletes it afterwards.

## Learn More

- [C# guide](https://github.com/stokker-technologies/dokime/blob/dev/docs/guides/sdks/csharp.md): parameters, observers, prompts, files, operations and the client.
- [Starter](https://github.com/stokker-technologies/dokime/tree/dev/sdk/csharp/examples/Starter): the project `dokime plugin new` creates.

## Development

From `sdk/csharp` in a [checkout of this repository](https://github.com/stokker-technologies/dokime#build):

```sh
mise run build
mise run test
```

`mise run generate -- --language csharp` from the repository root regenerates
the frozen C# projection. Generated
output remains tracked. Use `mise run format` to format authored sources.
