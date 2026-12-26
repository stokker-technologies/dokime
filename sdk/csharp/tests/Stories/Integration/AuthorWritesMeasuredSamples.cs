// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Clients.EvidenceResources;
using Dokime.Plugins;
using Dokime.Templates;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Stories.Support;
using Xunit;
using Context = Dokime.Templates.Context;

namespace Stories.Integration;

public sealed class AuthorWritesMeasuredSamples
{
  [Fact]
  public async Task AStepSendsItsWaveformInPartsThatFollowEachOther()
  {
    await using var server = await PluginServer.StartAsync(new ScopePlugin());
    var description = await server.Wire.DescribeAsync();
    T Section<T>() where T : IMessage<T>, new() =>
      new MessageParser<T>(() => new T()).ParseFrom(description.Declarations.Sections.Single(item => item.Type == new T().Descriptor.FullName).Payload);

    // Only Dokime's Own Contract Declares the Stream, With the Label and Row No Producer States.
    Assert.Empty(description.Declarations.Streams);
    var declared = Assert.Single(Section<StreamContracts>().Streams);
    Assert.Equal(("scope.waveform", "Waveform", "dokime.user.Waveform"), (declared.Identifier, declared.Label, declared.Row));

    var template = Assert.Single(Assert.Single(Section<Suites>().Suites_).Templates);
    var testCase = (await server.Wire.InvokeAsync<TestCasesMaterializeResponse>(description, template.Materialize,
      new TestCasesMaterializeRequest { Template = template.Metadata.Identifier })).TestCase;
    var origin = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = template.Metadata.Identifier, TestCase = testCase } };
    var parts = new List<SamplesAppendRequest>();
    var placed = new Timestamp { Seconds = 100 };
    await server.Wire.InvokeAsync<StepsExecuteResponse>(description, testCase.Steps[0].Operation,
      new StepsExecuteRequest { Execution = "run", Step = testCase.Steps[0].Metadata.Identifier, TestCase = testCase, Origin = origin }, "run", child =>
      {
        Assert.Equal(HostContracts.EvidenceSamplesAppend.Contract.Id, child.Operation);
        var part = SamplesAppendRequest.Parser.ParseFrom(child.Payload);
        parts.Add(part);
        return new SamplesAppendResponse { StartAt = part.StartAt ?? placed }.ToByteString();
      });

    // An Empty List Sent Nothing; the Rest Arrived in Messages of at Most 1 MiB, Counting Down the Rows Left.
    Assert.True(parts.Count > 1);
    Assert.Equal((ulong)ScopeTestTemplate.Rows, parts.Aggregate(0UL, (sum, part) => sum + part.Count));
    Assert.Null(parts[0].StartAt);
    ulong sent = 0;
    foreach (var part in parts)
    {
      Assert.Equal(("run", "scope.waveform", 1_000UL), (part.Execution, part.Stream, part.IntervalNs));
      Assert.Equal((ulong)ScopeTestTemplate.Rows - sent, part.Remaining);
      Assert.True(part.Columns.Length <= 1024 * 1024);
      if (sent > 0)
        Assert.Equal(placed + new Duration { Nanos = (int)(sent * 1_000) }, part.StartAt);
      sent += part.Count;
    }
  }

  [Fact]
  public async Task ACriterionReadsNumbersOfItsFieldsOwnType()
  {
    await using var server = await PluginServer.StartAsync(new MeterPlugin());
    var description = await server.Wire.DescribeAsync();
    var template = Assert.Single(Assert.Single(new MessageParser<Suites>(() => new Suites()).ParseFrom(
      description.Declarations.Sections.Single(item => item.Type == Suites.Descriptor.FullName).Payload).Suites_).Templates);
    var testCase = (await server.Wire.InvokeAsync<TestCasesMaterializeResponse>(description, template.Materialize,
      new TestCasesMaterializeRequest { Template = template.Metadata.Identifier })).TestCase;
    var origin = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = template.Metadata.Identifier, TestCase = testCase } };
    ulong count = 0;
    Task<StepsExecuteResponse> Read() => server.Wire.InvokeAsync<StepsExecuteResponse>(description, testCase.Steps[0].Operation,
      new StepsExecuteRequest { Execution = "run", Step = testCase.Steps[0].Metadata.Identifier, TestCase = testCase, Origin = origin }, "run", child =>
      {
        if (child.Operation == HostContracts.EvidenceSamplesCount.Contract.Id)
          return new SamplesCountResponse { Count = count }.ToByteString();
        var whole = new Dokime.Value { UnsignedInteger = ulong.MaxValue };
        var half = new Dokime.Value { Exact = new ExactNumber { Numerator = "7", Denominator = "2" } };
        var total = new Dokime.Value { Exact = new ExactNumber { Numerator = "36893488147419103230", Denominator = "1" } };
        return new Dokime.Clients.EvidenceStatisticsResponse
        {
          Statistics = count == 0 ? new() : new()
          {
            Count = count,
            Min = whole,
            Max = whole,
            First = whole,
            Last = whole,
            Sum = total,
            Mean = half,
            Median = half,
            P05 = half,
            P95 = half,
            P99 = half
          }
        }.ToByteString();
      });

    // An Empty Stream Counts Zero and Has No Statistics.
    var refused = await Assert.ThrowsAnyAsync<Exception>(Read);
    Assert.Contains("meter.energy Has No Values", refused.Message);
    // The Step Itself Compares What It Read.
    count = 2;
    await Read();
  }

  [Fact]
  public void ARowWithAListIsRefusedWhenItIsDeclared()
  {
    var refused = Assert.Throws<ArgumentException>(() => new SweepPlugin().Adapter.Build());
    Assert.Equal("Declare Stream sweep: Give points One Value per Row, Not a List", refused.Message);
  }

  public sealed class Waveform : Dokime.Templates.Stream<Waveform>
  {
    [Field("Voltage", Unit = "V")]
    public double Voltage
    {
      get; init;
    }
    [Field("Clipped")]
    public bool? Clipped
    {
      get; init;
    }
  }

  public sealed class ScopePlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<System.Type> Suites => [typeof(ScopeSuite)];
  }

  public sealed class ScopeSuite : Suite
  {
    public override IReadOnlyList<System.Type> Templates => [typeof(ScopeTestTemplate)];
  }

  public sealed class ScopeTestTemplate : TestTemplate
  {
    internal const int Rows = 200_000;
    public override IReadOnlyList<StreamSource> Streams => [typeof(Waveform)];

    [Step("Measure")]
    public async Task Measure(Context context)
    {
      await context.SampleAsync<Waveform>([]);
      var rows = Enumerable.Range(0, Rows).Select(index => new Waveform { Voltage = index, Clipped = index % 2 == 0 ? true : null }).ToArray();
      await context.SampleAsync(rows, interval: TimeSpan.FromMicroseconds(1));
    }
  }

  public sealed class Meter : Dokime.Templates.Stream<Meter>
  {
    [Field("Energy")]
    public ulong? Energy
    {
      get; init;
    }
  }

  public sealed class MeterPlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<System.Type> Suites => [typeof(MeterSuite)];
  }

  public sealed class MeterSuite : Suite
  {
    public override IReadOnlyList<System.Type> Templates => [typeof(MeterTestTemplate)];
  }

  public sealed class MeterTestTemplate : TestTemplate
  {
    public override IReadOnlyList<StreamSource> Streams => [typeof(Meter)];

    [Step("Read")]
    public async Task Read(Context context)
    {
      var count = await context.Samples<Meter>().CountAsync();
      Statistics<ulong> energy = await context.StatisticsAsync(Meter.Field(row => row.Energy));
      Assert.Equal((count, ulong.MaxValue, ulong.MaxValue, 3.5), (energy.Count, energy.Min, energy.Max, energy.Mean));
      Assert.Equal((UInt128)ulong.MaxValue * 2, energy.Sum);
    }
  }

  public sealed class Sweep : Dokime.Templates.Stream<Sweep>
  {
    [Field("Points")]
    public IReadOnlyList<double> Points { get; init; } = [];
  }

  public sealed class SweepPlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<System.Type> Suites => [typeof(SweepSuite)];
  }

  public sealed class SweepSuite : Suite
  {
    public override IReadOnlyList<System.Type> Templates => [typeof(SweepTestTemplate)];
  }

  public sealed class SweepTestTemplate : TestTemplate
  {
    public override IReadOnlyList<StreamSource> Streams => [typeof(Sweep)];

    [Step("Measure")]
    public Task Measure(Context context) => Task.CompletedTask;
  }
}
