// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Templates;

await new ThermalPlugin().RunAsync();

public sealed class ThermalPlugin : Dokime.Plugin
{
  public override string Version => "1.0.0";
  public override IReadOnlyList<Type> Suites => [typeof(ThermalSuite), typeof(CaptureSuite)];
  public override IReadOnlyList<Delegate> Operations => [(Func<Dokime.Operations.Context, byte[], Task<byte[]>>)Echo];
  public override IReadOnlyList<Type> Settings => [typeof(ThermalSettings)];

  [Dokime.Operations.Operation("thermal.echo", Visibility = Dokime.Operations.Visibility.Public)]
  public static Task<byte[]> Echo(Dokime.Operations.Context context, byte[] request) => Task.FromResult(request);
}

public sealed class ThermalSettings : Dokime.Operations.Settings
{
  public override IReadOnlyList<Dokime.Operations.Setting> Declarations =>
  [
    new Dokime.Operations.DurationSetting("Load Interval", "load_interval", TimeSpan.FromMilliseconds(1)),
    new Dokime.Operations.DurationSetting("Capture Interval", "capture_interval", TimeSpan.FromMilliseconds(50)),
  ];
}

public sealed class ThermalSuite : Suite
{
  public override string Identifier => "thermal.thermal";
  public override IReadOnlyList<Type> Templates => [typeof(CycleTestTemplate), typeof(LoadTestTemplate)];
}

[Row("Temperature", Package = "thermal")]
public sealed class Temperature : Dokime.Templates.Stream<Temperature>
{
  [Field("Temperature", Unit = "°C")]
  public double Celsius
  {
    get; init;
  }
}

[Row("Exact Counter", Package = "thermal")]
public sealed class Counter : Dokime.Templates.Stream<Counter>
{
  [Field("Count")]
  public ulong Value
  {
    get; init;
  }
}

// What the Chamber Controller Logged While It Ramped, Read Back at Once.
[Row("Ramp Profile", Package = "thermal")]
public sealed class RampProfile : Dokime.Templates.Stream<RampProfile>
{
  [Field("Setpoint", Unit = "°C")]
  public double Setpoint
  {
    get; init;
  }
  [Field("Heater On")]
  public bool? Heater
  {
    get; init;
  }
}

[Row("Door Check", Package = "thermal")]
public sealed class Door : Record<Door>
{
  [Field("Closed")]
  public bool Closed
  {
    get; init;
  }
}

// Approaches the Chamber Target on Each Granted Sample.
public sealed class TemperatureObserver : Observer<Temperature>
{
  private double celsius = 23.0;

  public override Task<Temperature> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default)
  {
    celsius += (84.0 - celsius) * 0.25;
    return Task.FromResult(new Temperature { Celsius = celsius });
  }
}

// A 1 kHz Stream Answers Each Host Window at Once.
public sealed class CounterObserver(StreamType<Counter>? stream = null, string intervalSetting = "") : WindowObserver<Counter>
{
  private static readonly Counter Reading = new() { Value = 1_152_921_504_606_847_975UL };

  public override StreamType<Counter> Stream => stream ?? base.Stream;
  public override TimeSpan Interval => TimeSpan.FromMilliseconds(1);
  public override string IntervalSetting => intervalSetting;
  public override Task<IReadOnlyList<Counter>> SampleAsync(Dokime.Operations.Context context, SampleWindow window, CancellationToken cancellationToken = default) =>
    Task.FromResult<IReadOnlyList<Counter>>(Enumerable.Repeat(Reading, checked((int)window.Count)).ToArray());
}

public sealed class CycleParameters : Parameters
{
  [Parameter("Temperature Limit", Unit = "°C")]
  public double Limit { get; init; } = 85.0;
}

public sealed class CycleTestTemplate : TestTemplate<CycleParameters>
{
  public override IReadOnlyList<Observer> Observers => [new TemperatureObserver(), new CounterObserver()];
  public override IReadOnlyList<StreamSource> Streams => [typeof(RampProfile)];
  public override IReadOnlyList<RecordType> Records => [typeof(Door)];

  public override Task InitializeAsync(Context context, CancellationToken cancellationToken = default) => context.LogAsync("Initialized", cancellationToken: cancellationToken);

  private static readonly Dokime.Operations.OperationPolicy Retried = new(Retries: new(3, TimeSpan.FromMilliseconds(100)));

  [Step("Ramp to Target", Policy = nameof(Retried), ReplaySafe = true)]
  public async Task Ramp(Context context)
  {
    RampProfile[] logged = [new() { Setpoint = 25.0, Heater = true }, new() { Setpoint = 60.0, Heater = true }, new() { Setpoint = 84.0 }];
    await context.SampleAsync(logged, interval: TimeSpan.FromSeconds(1));
    await context.ProgressAsync(1, 2, "Ramp to Target");
  }

  [Step("Hold", Repeatable = true)]
  public async Task Hold(Context context)
  {
    var answer = await context.PromptAsync("Is the Door Closed?", ["Yes", "No"]);
    await context.RecordAsync(new Door { Closed = answer == "Yes" });
    await context.SleepAsync(TimeSpan.FromMilliseconds(2500));
    await context.ProgressAsync(2, 2, "Hold");
  }

  [Criterion("Temperature Within Limit")]
  public async Task<Check[]> WithinLimit(Context context)
  {
    // The Host Settles Every Stream Before Criteria, While a Step's Last Samples May Still Be on Their Way When It Ends.
    var statistics = await context.StatisticsAsync(Temperature.Field(row => row.Celsius));
    var record = await context.Records<Door>(step: Hold).LastAsync();
    if (await context.Samples<RampProfile>().CountAsync() != 3)
      throw new InvalidOperationException("Read the Ramp Profile: Expected Three Samples");
    return
    [
      new Check("Peak Temperature", statistics.Max) { Max = Parameters.Limit, Unit = "°C" },
      new Check("Door Closed", record.Closed) { EqualTo = true },
    ];
  }

  public override Task CleanupAsync(Context context, CancellationToken cancellationToken = default) =>
    context.LogAsync("Cleaned Up", cancellationToken: cancellationToken);
}

public sealed class LoadParameters : Parameters
{
  [Parameter("Single Stream")]
  public bool Burst
  {
    get; init;
  }
}

public sealed class LoadTestTemplate : TestTemplate<LoadParameters>
{
  public override string Label => "Thermal Load";
  public override IReadOnlyList<Observer> Observers =>
  [
    .. Enumerable.Range(0, 128).Select(index => new CounterObserver(Counter.Named($"Channel {index:000}", $"channel_{index:000}"))),
    new CounterObserver(Counter.Named("Single-Stream Ceiling", "burst"), "load_interval"),
  ];

  public override Case Materialize() => new()
  {
    Streams = Parameters.Burst ? [Burst] : [.. Enumerable.Range(0, 128).Select(Channel)]
  };

  private static StreamType Burst => Counter.Named("Single-Stream Ceiling", "burst");
  private static StreamSource Channel(int index) => Counter.Named($"Channel {index:000}", $"channel_{index:000}");

  public override Task InitializeAsync(Context context, CancellationToken cancellationToken = default) =>
      context.ProgressAsync(0, 1, "Hold", cancellationToken: cancellationToken);

  [Step("Hold")]
  public Task Hold(Context context) => context.CancelledAsync();
}
