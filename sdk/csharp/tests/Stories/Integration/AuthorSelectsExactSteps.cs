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
using Type = System.Type;
using Value = Dokime.Value;

namespace Stories.Integration;

public sealed class AuthorSelectsExactSteps
{
  public sealed class ChannelsPlugin : Dokime.Plugin
  {
    public override IReadOnlyList<Type> Suites => [typeof(ChannelsSuite)];
  }

  public sealed class ChannelsSuite : Suite
  {
    public override string Identifier => "channels.sweep";
    public override IReadOnlyList<Type> Templates => [typeof(ChannelsTestTemplate), typeof(RefusedTestTemplate)];
  }

  public sealed class Reading : Record<Reading>
  {
    [Field("Channel")]
    public long Channel
    {
      get; init;
    }
  }

  public sealed class ChannelsTestTemplate : TestTemplate
  {
    public override IReadOnlyList<RecordType> Records => [typeof(Reading)];

    public override Case Materialize() => new()
    {
      Steps =
      [
        new Step("Channel 2", Measure) { Identifier = "channel_2", Arguments = new() { ["channel"] = 2L } },
        new Step("Channel 4", Measure) { Identifier = "channel_4", Arguments = new() { ["channel"] = 4L } },
      ]
    };

    [Step("Measure", Identifier = "measure_channel")]
    public Task Measure(Context context, long channel, CancellationToken cancellationToken)
    {
      Assert.True(cancellationToken.CanBeCanceled);
      return context.RecordAsync(new Reading { Channel = channel });
    }

    [Criterion("Read Back")]
    public async Task<Check[]> ReadBack(Context context)
    {
      Assert.Equal("Select Step Measure: Several Steps Run It, So Name One by Its Identifier: channel_2, channel_4",
        Assert.Throws<ArgumentException>(() => context.Records<Reading>(step: Measure)).Message);
      Assert.Equal("Select Step channel_3: Name a Step This Case Runs: channel_2, channel_4",
        Assert.Throws<ArgumentException>(() => context.Records<Reading>(step: "channel_3")).Message);
      var last = await context.Records<Reading>(step: "channel_4").LastAsync();
      return [new Check("Last Channel", last.Channel) { EqualTo = 4 }, new Check("Ripple", 3.5f) { Min = 0, Max = (Int128)20, Unit = "mV" }];
    }
  }

  public sealed class RefusedParameters : Parameters
  {
    [Parameter("Choice")]
    public string Choice { get; init; } = "";
  }

  public sealed class RefusedTestTemplate : TestTemplate<RefusedParameters>
  {
    public override Case Materialize() => new()
    {
      Steps = Parameters.Choice switch
      {
        "undeclared" => [new Step("Other", Other)],
        "missing" => [new Step("Measure", Measure)],
        "unknown" => [new Step("Measure", Measure) { Arguments = new() { ["channel"] = 1L, ["gain"] = 2L } }],
        "mistyped" => [new Step("Measure", Measure) { Arguments = new() { ["channel"] = "1" } }],
        _ => [Channel(1), Channel(2)],
      }
    };

    [Step("Measure")]
    public Task Measure(Context context, long channel) => Task.CompletedTask;
    public Task Other(Context context) => Task.CompletedTask;
    private Step Channel(long channel) => new("Measure", Measure) { Arguments = new() { ["channel"] = channel } };
  }

  [Fact]
  public async Task StepsSharingAMethodKeepTheirOwnArgumentsAndEvidence()
  {
    await using var server = await PluginServer.StartAsync(new ChannelsPlugin());
    var description = await server.Wire.DescribeAsync();
    var testCase = await MaterializeAsync(server, description, "channels");
    Assert.Equal(["channels.sweep.channels.channel_2", "channels.sweep.channels.channel_4"], testCase.Steps.Select(step => step.Metadata.Identifier));
    Assert.All(testCase.Steps, step => Assert.Equal("channels.sweep.channels.measure_channel", step.Operation));
    var origin = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = "channels.sweep.channels", TestCase = testCase } };
    var stored = new Dictionary<string, ByteString>();
    foreach (var step in testCase.Steps)
      await server.Wire.InvokeAsync<StepsExecuteResponse>(description, step.Operation,
        new StepsExecuteRequest { Execution = "run", Step = step.Metadata.Identifier, TestCase = testCase, Origin = origin }, "run", child =>
        {
          if (child.Operation == "harmos.plugin.v1.Time/Get")
            return new Harmos.Clients.TimeGetResponse { Now = new Timestamp { Seconds = 120 } }.ToByteString();
          stored.Add(step.Metadata.Identifier, RecordsAppendRequest.Parser.ParseFrom(child.Payload).Payload);
          return new RecordsAppendResponse { Ordinal = 1 }.ToByteString();
        });
    Assert.Equal([2L, 4L], stored.OrderBy(item => item.Key).Select(item => Payload<Reading>.Unpack(item.Value).Channel));
    var outcome = await server.Wire.InvokeAsync<CriteriaEvaluateResponse>(description, testCase.Criteria[0].Operation,
      new CriteriaEvaluateRequest { Execution = "run", Criterion = testCase.Criteria[0].Metadata.Identifier, TestCase = testCase, Origin = origin }, "run", child =>
        new RecordsListResponse { Last = new CapturedRecord { Payload = stored[RecordsListRequest.Parser.ParseFrom(child.Payload).Selection.Scope.StepId] } }.ToByteString());
    Assert.Equal(
      [
        new CriterionCheck { Label = "Last Channel", Value = new Value { Integer = 4 }, Equals_ = new Value { Integer = 4 } },
        new CriterionCheck
        {
          Label = "Ripple",
          Value = new Value { Number = 3.5 },
          Min = new Value { Integer = 0 },
          Max = new Value { Exact = new ExactNumber { Numerator = "20", Denominator = "1" } },
          Unit = "mV",
        },
      ], outcome.Checks.Checks);

    // A Case the Template No Longer Builds Is Refused Before Any Step Runs.
    var changed = testCase.Clone();
    changed.Steps.RemoveAt(1);
    var stale = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = "channels.sweep.channels", TestCase = changed } };
    var refused = await Assert.ThrowsAsync<Harmos.OperationException>(() => server.Wire.InvokeAsync<StepsExecuteResponse>(description, changed.Steps[0].Operation,
      new StepsExecuteRequest { Execution = "stale", Step = changed.Steps[0].Metadata.Identifier, TestCase = changed, Origin = stale }, "stale"));
    Assert.Contains("Create the Case Again", refused.Message);
  }

  [Theory]
  [InlineData("undeclared", "Materialize Step Other: Pass a Method of RefusedTestTemplate Marked [Step]")]
  [InlineData("missing", "Materialize Step Measure: Pass the Arguments Its Method Takes; Measure Needs channel")]
  [InlineData("unknown", "Materialize Step Measure: Pass the Arguments Its Method Takes; Measure Takes No gain")]
  [InlineData("mistyped", "Materialize Step Measure: Pass channel as Int64, Not String")]
  [InlineData("repeated", "Materialize Step Measure: Give It an Identifier No Other Step of the Case Has, Not channels.sweep.refused.measure")]
  public async Task ACaseRefusesStepsItsTemplateCannotRun(string choice, string refusal)
  {
    await using var server = await PluginServer.StartAsync(new ChannelsPlugin());
    var description = await server.Wire.DescribeAsync();
    var error = await Assert.ThrowsAsync<Harmos.OperationException>(() => MaterializeAsync(server, description, "refused", new Value { Text = choice }));
    Assert.Contains(refusal, error.Message);
  }

  private static async Task<TestCase> MaterializeAsync(PluginServer server, Wire.Description description, string template, Value? choice = null)
  {
    var request = new TestCasesMaterializeRequest { Template = $"channels.sweep.{template}" };
    if (choice is not null)
      request.Parameters.Add("choice", choice);
    return (await server.Wire.InvokeAsync<TestCasesMaterializeResponse>(description, $"{request.Template}.materialize", request)).TestCase;
  }
}
