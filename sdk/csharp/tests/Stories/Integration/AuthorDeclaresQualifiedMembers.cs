// SPDX-License-Identifier: Apache-2.0

using System.Text.Json.Nodes;
using Dokime;
using Dokime.Plugins;
using Dokime.Templates;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Stories.Support;
using Xunit;

namespace Stories.Integration;

public sealed class AuthorDeclaresQualifiedMembers
{
  [Fact]
  public void PluginMetadataIsContributedAndALabelIsRequired()
  {
    var declarations = new MeterPlugin().Adapter.Build().Declarations();
    var section = Assert.Single(declarations.Sections, item => item.Type == Metadata.Descriptor.FullName);
    var metadata = Metadata.Parser.ParseFrom(section.Payload);
    Assert.Equal("meter", metadata.Identifier);
    Assert.Equal("Meter", metadata.Label);
    Assert.Equal("Reads voltage.", metadata.Description);
    Assert.Equal("bench", Assert.Single(metadata.Tags));
    Assert.Equal("can", metadata.Attributes["bus"].Text);
    var error = Assert.Throws<ArgumentException>(() => new UnlabelledPlugin().Describe());
    Assert.Equal("Declare Plugin unlabelled: Give It a Label", error.Message);
  }

  private sealed class MeterPlugin : Dokime.Plugin
  {
    public override string Description => "Reads voltage.";
    public override IReadOnlyList<string> Tags => ["bench"];
    public override IReadOnlyDictionary<string, object?> Attributes => new Dictionary<string, object?> { ["bus"] = "can" };
  }

  private sealed class UnlabelledPlugin : Dokime.Plugin
  {
    public override string Label => " ";
  }

  [Fact]
  public async Task UntypedOperationUsesTheLibraryChildCarrierWithoutAPeerContract()
  {
    var plugin = new CallerPlugin();
    await using var server = await PluginServer.StartAsync(plugin);
    var description = await server.Wire.DescribeAsync();
    Assert.DoesNotContain(description.Declarations.Requires, item => item.Id == "device.measure");
    var reply = await server.Wire.InvokeAsync<Metadata>(description, "caller.measure", new Metadata { Identifier = "reading" }, child: child =>
    {
      Assert.Equal("device.measure", child.Operation);
      Assert.Equal("reading", JsonNode.Parse(child.Json)!["identifier"]!.GetValue<string>());
      Assert.Empty(child.Payload);
      Assert.Empty(child.Fingerprint);
      return ByteString.CopyFromUtf8("{\"identifier\":\"reading\",\"label\":\"Reading\"}");
    });
    Assert.Equal(new Metadata { Identifier = "reading", Label = "Reading" }, reply);
  }

  [Fact]
  public void LanesPreserveDeclarationsAndOperationAssignments()
  {
    var description = new LanePlugin().Describe();
    var lane = Assert.Single(description.Lanes);
    Assert.Equal("instrument", lane.Name);
    Assert.True(lane.Serial);
    Assert.Equal("instrument", Assert.Single(description.Operations, item => item.Identifier == "lane.measure").Lane);

    Assert.Throws<ArgumentException>(() => new UnlanedPlugin().Describe());
  }

  private sealed class CallerPlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<Delegate> Operations => [Measure];

    [Dokime.Operations.Operation("caller.measure")]
    public static async Task<Metadata> Measure(Dokime.Operations.Context context, Metadata request)
    {
      var response = await context.Operation("device.measure", new
      {
        identifier = request.Identifier
      });
      return new Metadata { Identifier = response!["identifier"]!.GetValue<string>(), Label = response["label"]!.GetValue<string>() };
    }
  }

  private sealed class LanePlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<Lane> Lanes => [Lane.Serial("instrument")];
    public override IReadOnlyList<Delegate> Operations => [Measure];

    [Dokime.Operations.Operation("lane.measure", Lane = "instrument")]
    public static Task<double> Measure(Dokime.Operations.Context context, double value) => Task.FromResult(value);
  }

  // Assigns an Operation to a Lane It Never Lists.
  private sealed class UnlanedPlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<Delegate> Operations => [LanePlugin.Measure];
  }

  [Fact]
  public async Task PluginHooksUseProtectedWellKnownOperationsAndAuthorState()
  {
    var plugin = new LifecyclePlugin();
    Assert.Empty(plugin.Events);
    await using var server = await PluginServer.StartAsync(plugin);
    var description = await server.Wire.DescribeAsync();
    foreach (var name in new[] { "initialize", "finalize" })
    {
      var identifier = $"{plugin.Identifier}.{name}";
      var operation = Assert.Single(description.Declarations.Operations, value => value.Id == identifier);
      Assert.Equal(Harmos.Visibility.Protected, operation.Visibility);
      Assert.Equal("google.protobuf.Empty", operation.Request);
      Assert.Equal("google.protobuf.Empty", operation.Response);
      await server.Wire.InvokeAsync<Empty>(description, identifier, new Empty());
    }
    Assert.Equal(new[] { "initialize", "finalize" }, plugin.Events);
  }

  private sealed class LifecyclePlugin : Dokime.Plugin
  {
    internal List<string> Events { get; } = [];
    public override Task InitializeAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default)
    {
      Assert.Same(this, context.Plugin);
      Events.Add("initialize");
      return Task.CompletedTask;
    }
    public override Task FinalizeAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default)
    {
      Assert.Same(this, context.Plugin);
      Events.Add("finalize");
      return Task.CompletedTask;
    }
  }

  [Fact]
  public async Task TraceabilityOverrideDeclaresAProtectedReaderAndEncodesEntries()
  {
    var plugin = new TraceabilityPlugin();
    await using var server = await PluginServer.StartAsync(plugin);
    var description = await server.Wire.DescribeAsync();
    var section = Assert.Single(description.Declarations.Sections, item => item.Type == TraceabilityContribution.Descriptor.FullName);
    var read = TraceabilityContribution.Parser.ParseFrom(section.Payload).Read;
    Assert.Equal($"{plugin.Identifier}.traceability.read", read);
    Assert.Equal(Harmos.Visibility.Protected, Assert.Single(description.Declarations.Operations, item => item.Id == read).Visibility);
    var response = await server.Wire.InvokeAsync<TraceabilityReadResponse>(description, read, new TraceabilityReadRequest());
    Assert.Collection(response.Entries,
      entry =>
      {
        Assert.Equal(new Metadata { Identifier = "voltage", Label = "Voltage" }, entry.Metadata);
        Assert.Equal(new Dokime.Value { Number = 3.3 }, entry.Value);
        Assert.Equal("V", entry.Unit);
        Assert.Equal("Supply", entry.Section);
        Assert.Empty(entry.Source);
      },
      entry =>
      {
        Assert.Equal("serial", entry.Metadata.Identifier);
        Assert.Equal(new Dokime.Value { Text = "A123" }, entry.Value);
      });
  }

  [Fact]
  public async Task PluginWithoutTraceabilityDeclaresNeitherSectionNorReader()
  {
    var plugin = new LifecyclePlugin();
    await using var server = await PluginServer.StartAsync(plugin);
    var description = await server.Wire.DescribeAsync();
    Assert.DoesNotContain(description.Declarations.Sections, item => item.Type == TraceabilityContribution.Descriptor.FullName);
    Assert.DoesNotContain(description.Declarations.Operations, item => item.Id == $"{plugin.Identifier}.traceability.read");
  }

  private sealed class TraceabilityPlugin : Dokime.Plugin
  {
    public override Task<IReadOnlyList<Dokime.Operations.TraceabilityEntry>> TraceabilityAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default)
    {
      Assert.Same(this, context.Plugin);
      Assert.Equal(context.CancellationToken, cancellationToken);
      return Task.FromResult<IReadOnlyList<Dokime.Operations.TraceabilityEntry>>([
        new() { Identifier = "voltage", Value = 3.3, Label = "Voltage", Unit = "V", Section = "Supply" },
        new() { Identifier = "serial", Value = "A123" }
      ]);
    }
  }

  [Fact]
  public void ClassesDeclareQualifiedMembersWithoutRunningThem()
  {
    var plugin = new ExamplePlugin();
    var description = plugin.Describe();
    var suite = Assert.Single(description.Suites);
    var template = Assert.Single(suite.Templates);
    Assert.Equal("example.capture.confirmation", template.Identifier);
    Assert.Equal("example.capture.confirmation.confirm", Assert.Single(template.Steps));
    Assert.Equal("example.capture.confirmation.confirmed", Assert.Single(template.Criteria));
    Assert.Equal("example.capture.confirmation.confirmation", Assert.Single(template.Records));
    Assert.Equal(0, plugin.Reads);
  }

  [Fact]
  public void PlainPayloadsPreserveTypedValues()
  {
    RoundTrip(true);
    RoundTrip("plain");
    RoundTrip(long.MinValue);
    RoundTrip(2.125);
    Assert.Equal(new byte[] { 0, 1, 255 }, Payload<byte[]>.Unpack(Payload<byte[]>.Pack([0, 1, 255]).ToByteString()));
    RoundTrip(new BoolValue { Value = true });
  }

  [Fact]
  public void OperationContextHasNoExecutionOrCarrierEscapeHatch()
  {
    var properties = typeof(Dokime.Operations.Context).GetProperties().Select(property => property.Name);
    Assert.DoesNotContain("Execution", properties);
    Assert.DoesNotContain("Host", properties);
    Assert.DoesNotContain("Transport", properties);
    Assert.Contains("Plugin", properties);
  }

  private static void RoundTrip<T>(T value) => Assert.Equal(value, Payload<T>.Unpack(Payload<T>.Pack(value).ToByteString()));
}
