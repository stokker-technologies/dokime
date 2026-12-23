// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Documents;
using Dokime.Templates;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Stories.Support;
using Xunit;
using Document = Dokime.Documents.Document;
using Section = Dokime.Documents.Section;

namespace Stories.Integration;

public sealed class AuthorDeclaresAMeasurement
{
  [Fact]
  public void DeclaredLabelsUnitsAndNamesReachTheHostOnce()
  {
    var declarations = new BenchPlugin().Adapter.Build().Declarations();
    T Section<T>() where T : IMessage<T>, new() =>
      new MessageParser<T>(() => new T()).ParseFrom(declarations.Sections.Single(item => item.Type == new T().Descriptor.FullName).Payload);

    // Every Stream Carries Its Fields; the Named Ones Share Them.
    var streams = Section<StreamContracts>().Streams;
    Assert.Equal(["bench.rail", "bench.channel_2", "bench.trace"], streams.Select(stream => stream.Identifier));
    Assert.Equal([("voltage", "Output Voltage", "V"), ("load_current", "Load Current", "A")],
      streams[1].Fields.Select(field => (field.Identifier, field.Label, field.Unit)));
    Assert.Equal(["Output Rail", "Channel 2", "Trace"], declarations.Streams.Select(stream => stream.Description));

    // Two Lists Naming One Record Store It Once, Under the Plugin.
    var record = Assert.Single(Section<RecordContracts>().Records);
    Assert.Equal(("bench.trip", "Protection Trip", "dokime.user.Trip"), (record.Metadata.Identifier, record.Metadata.Label, record.Message));

    // Documents Read the Stored Names, and Leave Field Labels to the Host.
    var template = Assert.Single(Assert.Single(Section<Suites>().Suites_).Templates);
    var plot = Assert.Single(Assert.Single(template.ExecutionDocument.Sections).Cards).Plot;
    Assert.Equal("Output Voltage", plot.Metadata.Label);
    Assert.Equal(["bench.rail", "bench.channel_2"], plot.Traces.Select(trace => trace.Y.Stream.Identifier));
    Assert.All(plot.Traces, trace => Assert.Empty(trace.Y.Label));
    Assert.Equal(["bench.trip"], plot.MarkerRecords);
    Assert.Equal((FilterOperator.Gt, 1.5), (plot.Filters[0].Operator, plot.Filters[0].Value.Number));
    Assert.Equal("bench.trip", plot.Filters[1].Expression.Transform.At.RecordType);

    // Parameters Take Their Defaults From the Properties.
    var parameters = template.Parameters.ToDictionary(parameter => parameter.Metadata.Identifier);
    Assert.Equal(["loads", "nominal", "mode", "cycles", "serial_number"], parameters.Keys);
    Assert.Equal([0.0, 1.0], parameters["loads"].Expression.Literal.List.Values.Select(value => value.Number));
    Assert.Equal(("V", 0.0, 300.0), (parameters["nominal"].Unit, parameters["nominal"].Min, parameters["nominal"].Max));
    Assert.True(parameters["nominal"].Expansion.Cartesian);
    Assert.Equal(["slow", "fast"], parameters["mode"].Choices.Select(choice => choice.Text));
    Assert.False(parameters["cycles"].Required);
    Assert.True(parameters["serial_number"].Required);
    Assert.Null(parameters["serial_number"].Expression);
  }

  [Fact]
  public async Task ObserversAnswerRowsAndWholeWindows()
  {
    await using var server = await PluginServer.StartAsync(new BenchPlugin());
    async Task<byte[]> Window(string stream) =>
      (await server.Wire.WindowAsync(stream, "execution-a", new Timestamp { Seconds = 123 }, new Duration { Seconds = 1 }, 2)).ToByteArray();

    // One Instance Answers a Period's Samples, So Its Fields Carry Over.
    var rows = new CodedInputStream(await Window("bench.rail"));
    Assert.Equal([1.0, 2.0], Column(rows, FieldCodec.ForDouble));
    Assert.Equal([0.5, 0.5], Column(rows, FieldCodec.ForDouble));

    var window = new CodedInputStream(await Window("bench.trace"));
    Assert.Equal([ulong.MaxValue, ulong.MaxValue], Column(window, FieldCodec.ForUInt64));
    Assert.Equal([true, true], Column(window, FieldCodec.ForBool));

    static IEnumerable<T> Column<T>(CodedInputStream input, Func<uint, FieldCodec<T>> codec)
    {
      var values = new Google.Protobuf.Collections.RepeatedField<T>();
      values.AddEntriesFrom(input, codec(input.ReadTag()));
      return values;
    }
  }

  [Fact]
  public async Task OneReadFillsSeveralStreams()
  {
    await using var server = await PluginServer.StartAsync(new ObserverPlugin<SupplyObserver>());
    var ticks = await server.Wire.TicksAsync(["observer.input", "observer.output", "observer.relay", "observer.fan"], 3);

    // Two Streams Share One Class, a Null Row Is Left Out, and a Failed Tick Is Missing From Every Stream.
    Assert.Equal(
    [
      ("observer.input", new Rail { Voltage = 24 }),
      ("observer.output", new Rail { Voltage = 12 }),
      ("observer.fan", new Fan { Speed = 900 }),
      ("observer.fan", new Fan { Speed = 910 }),
    ], Rows(ticks[0]!));
    Assert.Null(ticks[1]);
    Assert.Equal(
    [
      ("observer.input", new Rail { Voltage = 24 }),
      ("observer.output", new Rail { Voltage = 12 }),
      ("observer.relay", new Relay { Closed = true }),
    ], Rows(ticks[2]!));

    static IEnumerable<(string, object)> Rows(IEnumerable<(string Stream, ByteString Row)> tick) => tick.Select(item => (item.Stream, item.Stream switch
    {
      "observer.relay" => Read(new Relay(), item.Row),
      "observer.fan" => Read(new Fan(), item.Row),
      _ => (object)Read(new Rail(), item.Row),
    }));
    static IMessage Read(IMessage row, ByteString bytes) => row.Descriptor.Parser.ParseFrom(bytes);
  }

  [Fact]
  public void ObserversRefuseStreamsTheirRowsDoNotName()
  {
    Assert.Equal("Declare Observer MismatchedObserver: List in Streams One of Rail, Fan, in That Order", Refused<MismatchedObserver>());
    Assert.Equal("Name Stream Trip: Derive It From Stream<Trip>", Refused<TripObserver>());
    Assert.Equal("Declare Observer of rail: Feed Each Stream From One Observer", Refused<RepeatedObserver>());

    static string Refused<TObserver>() where TObserver : Observer, new() => Assert.Throws<ArgumentException>(() => new ObserverPlugin<TObserver>().Adapter.Build()).Message;
  }

  [Fact]
  public void RowsKeepEveryValue()
  {
    IMessage<Reading> reading = new Reading { Total = ulong.MaxValue, Offset = 0.0, Note = "", Samples = [1.5, 0.0], Raw = ByteString.CopyFrom(0, 255) };
    var read = reading.Descriptor.Parser.ParseFrom(reading.ToByteString());
    Assert.Equal(reading, read);
    var copy = Assert.IsType<Reading>(read);
    Assert.Equal((ulong.MaxValue, 0.0, "", null), (copy.Total, copy.Offset, copy.Note, copy.Missing));
    Assert.Equal([1.5, 0.0], copy.Samples);
  }

  [Fact]
  public void MistakesAreRefusedWithTheirCorrection()
  {
    Assert.Equal("Declare Unlabelled: Label Voltage With [Field(\"...\")]", Refused(() => Unlabelled.Field(row => row.Voltage)));
    Assert.Equal("Compare Expression: Compare It With a Value, Not Another Expression", Refused(() => _ = Rail.Field(row => row.Voltage) > Rail.Field(row => row.LoadCurrent)));
    Assert.Equal("Name Record Rail: Derive It From Record<Rail>", Refused(() => { RecordType record = typeof(Rail); }));
    Assert.Equal("Declare Parameter Level: Supply Finite Numbers", Refused(() => Parameters.Declare(typeof(Unbounded)).ToArray()));
    Assert.Equal("Declare Parameter Title: Give Its Property an Initializer, or Make It required or Nullable",
      Refused(() => Parameters.Declare(typeof(Untitled)).ToArray()));

    static string Refused(Action action) => Assert.Throws<ArgumentException>(action).Message;
  }

  [Row("Output Rail")]
  public sealed class Rail : Dokime.Templates.Stream<Rail>
  {
    [Field("Output Voltage", Unit = "V")]
    public double Voltage
    {
      get; init;
    }
    [Field("Load Current", Unit = "A")]
    public double LoadCurrent
    {
      get; init;
    }
  }

  public sealed class Trace : Dokime.Templates.Stream<Trace>
  {
    [Field("Count")]
    public required ulong Count
    {
      get; init;
    }
    [Field("Valid")]
    public bool Valid
    {
      get; init;
    }
  }

  [Row("Protection Trip")]
  public sealed class Trip : Record<Trip>
  {
    [Field("Reason")]
    public string Reason { get; init; } = "";
  }

  public sealed class Reading : Record<Reading>
  {
    [Field("Total")]
    public ulong Total
    {
      get; init;
    }
    [Field("Offset")]
    public double? Offset
    {
      get; init;
    }
    [Field("Note")]
    public string? Note
    {
      get; init;
    }
    [Field("Missing")]
    public string? Missing
    {
      get; init;
    }
    [Field("Samples")]
    public IReadOnlyList<double> Samples { get; init; } = [];
    [Field("Raw")]
    public ByteString Raw { get; init; } = ByteString.Empty;
  }

  public sealed class Unlabelled : Record<Unlabelled>
  {
    public double Voltage
    {
      get; init;
    }
  }

  public sealed class SweepParameters : Parameters
  {
    [Parameter("Loads", Unit = "A", MinItems = 1)]
    public IReadOnlyList<double> Loads { get; init; } = [0.0, 1.0];
    [Parameter("Nominal Voltage", Unit = "V", Sweep = new[] { 12.0, 24.0 }, Min = 0, Max = 300)]
    public double Nominal
    {
      get; init;
    }
    [Parameter("Mode", Choices = new[] { "slow", "fast" })]
    public string Mode { get; init; } = "slow";
    [Parameter("Cycles")]
    public uint? Cycles
    {
      get; init;
    }
    [Parameter("Serial Number")]
    public required string SerialNumber
    {
      get; init;
    }
  }

  public sealed class Unbounded : Parameters
  {
    [Parameter("Level")]
    public double Level { get; init; } = double.NaN;
  }

  public sealed class Untitled : Parameters
  {
    [Parameter("Title")]
    public string Title { get; init; } = null!;
  }

  public sealed class RailObserver(StreamType? stream = null) : Observer<Rail>
  {
    private double voltage;
    public override IReadOnlyList<StreamType> Streams => stream is null ? base.Streams : [stream];
    public override IReadOnlyList<RecordType> Records => [typeof(Trip)];
    public override Task<Rail> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
      Task.FromResult(new Rail { Voltage = ++voltage, LoadCurrent = 0.5 });
  }

  public sealed class TraceObserver : WindowObserver<Trace>
  {
    public override Task<IReadOnlyList<Trace>> SampleAsync(Dokime.Operations.Context context, SampleWindow window, CancellationToken cancellationToken = default) =>
      Task.FromResult<IReadOnlyList<Trace>>(Enumerable.Repeat(new Trace { Count = ulong.MaxValue, Valid = true }, (int)window.Count).ToArray());
  }

  public sealed class Relay : Dokime.Templates.Stream<Relay>
  {
    [Field("Closed")]
    public bool Closed
    {
      get; init;
    }
  }

  public sealed class Fan : Dokime.Templates.Stream<Fan>
  {
    [Field("Fan Speed", Unit = "rpm")]
    public double Speed
    {
      get; init;
    }
  }

  public sealed class SupplyObserver : Observer<(Rail, Rail, Relay?, IReadOnlyList<Fan>)>
  {
    private int tick;
    public override IReadOnlyList<StreamType> Streams => [Rail.Named("Input", "input"), Rail.Named("Output", "output"), typeof(Relay), typeof(Fan)];
    public override Task<(Rail, Rail, Relay?, IReadOnlyList<Fan>)> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
      ++tick == 2 ? throw new InvalidOperationException("Supply Disconnected") : Task.FromResult<(Rail, Rail, Relay?, IReadOnlyList<Fan>)>((
        new()
        {
          Voltage = 24
        }, new()
        {
          Voltage = 12
        }, tick == 1 ? null : new()
        {
          Closed = true
        },
        tick == 1 ? [new() { Speed = 900 }, new() { Speed = 910 }] : []));
  }

  public sealed class MismatchedObserver : Observer<(Rail, Fan)>
  {
    public override IReadOnlyList<StreamType> Streams => [typeof(Fan), typeof(Rail)];
    public override Task<(Rail, Fan)> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) => throw new NotSupportedException();
  }

  public sealed class TripObserver : Observer<(Rail, Trip)>
  {
    public override Task<(Rail, Trip)> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) => throw new NotSupportedException();
  }

  public sealed class RepeatedObserver : Observer<(Rail, Rail)>
  {
    public override Task<(Rail, Rail)> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) => throw new NotSupportedException();
  }

  public sealed class ObserverTestTemplate<TObserver> : TestTemplate where TObserver : Observer, new()
  {
    public override string Identifier => "observer";
    public override string Label => "Observer";
    public override IReadOnlyList<Observer> Observers => [new TObserver()];
  }

  public sealed class ObserverSuite<TObserver> : Suite where TObserver : Observer, new()
  {
    public override string Identifier => "observer";
    public override string Label => "Observer";
    public override IReadOnlyList<System.Type> Templates => [typeof(ObserverTestTemplate<TObserver>)];
  }

  public sealed class ObserverPlugin<TObserver> : Dokime.Plugin where TObserver : Observer, new()
  {
    public override string Version => "1.0.0";
    public override string Identifier => "observer";
    public override string Label => "Observer";
    public override IReadOnlyList<System.Type> Suites => [typeof(ObserverSuite<TObserver>)];
  }

  public sealed class SweepTestTemplate : TestTemplate<SweepParameters>
  {
    private static readonly StreamType<Rail> Second = Rail.Named("Channel 2", "channel_2");
    private static readonly TimeSeries Voltages = new()
    {
      Y = [Rail.Field(row => row.Voltage), Second.Field(row => row.Voltage)],
      Markers = [typeof(Trip)],
      Filters = [Rail.Field(row => row.LoadCurrent) > 1.5, Rail.Field(row => row.Voltage).At(typeof(Trip), TimeSpan.FromSeconds(0.5)) != 0.0],
    };
    public override Document ExecutionDocument => new("Report") { Sections = [new Section("Supply") { Cards = [Voltages] }] };
    public override IReadOnlyList<Observer> Observers => [new RailObserver(), new RailObserver(Second), new TraceObserver()];
    public override IReadOnlyList<RecordType> Records => [typeof(Trip)];
  }

  public sealed class SweepSuite : Suite
  {
    public override IReadOnlyList<System.Type> Templates => [typeof(SweepTestTemplate)];
  }

  public sealed class BenchPlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<System.Type> Suites => [typeof(SweepSuite)];
  }
}
