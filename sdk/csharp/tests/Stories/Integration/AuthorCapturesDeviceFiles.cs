// SPDX-License-Identifier: Apache-2.0

using Dokime;
using Dokime.Clients.EvidenceResources;
using Dokime.Clients.FilesResources;
using Dokime.Plugins;
using Dokime.Templates;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Stories.Support;
using Xunit;
using Context = Dokime.Templates.Context;

namespace Stories.Integration;

public sealed class AuthorCapturesDeviceFiles
{
  [Fact]
  public async Task ACaptureStartedInOneStepStopsInTheNextWhichNotesWhatItHeld()
  {
    await using var server = await PluginServer.StartAsync(new SoakPlugin());
    var description = await server.Wire.DescribeAsync();
    var template = Assert.Single(Assert.Single(Suites.Parser.ParseFrom(
      description.Declarations.Sections.Single(item => item.Type == Suites.Descriptor.FullName).Payload).Suites_).Templates);
    var testCase = (await server.Wire.InvokeAsync<TestCasesMaterializeResponse>(description, template.Materialize,
      new TestCasesMaterializeRequest { Template = template.Metadata.Identifier })).TestCase;
    var origin = new Origin { PluginRun = new PluginRun { Plugin = description.Id, Template = template.Metadata.Identifier, TestCase = testCase } };
    var sent = new List<string>();
    foreach (var step in testCase.Steps)
      await server.Wire.InvokeAsync<StepsExecuteResponse>(description, step.Operation,
        new StepsExecuteRequest { Execution = "run", Step = step.Metadata.Identifier, TestCase = testCase, Origin = origin }, "run", Answer);

    // Each Source Is Sent as Written; a Setting Replaces the Interval of One Second.
    Assert.Equal(
    [
      "copy /etc/device/config.toml to config.toml",
      "stream /var/log/device/*.log but old.log to logs every 1000 ms",
      "mirror /var/log/device/newest *.log to latest every 250 ms",
      "stop 7",
      "note 40 B, Vanished After 32 B",
    ], sent);

    ByteString Answer(Wire.Child child)
    {
      if (child.Operation == HostContracts.FilesCapturesCopy.Contract.Id)
      {
        var request = CapturesCopyRequest.Parser.ParseFrom(child.Payload);
        sent.Add($"copy {request.Source.Plugin} to {request.Output}");
        return new CapturesCopyResponse().ToByteString();
      }
      if (child.Operation == HostContracts.FilesCapturesStream.Contract.Id)
      {
        var request = CapturesStreamRequest.Parser.ParseFrom(child.Payload);
        sent.Add($"stream {request.Source.Host}/{Assert.Single(request.Source.Include)} but {Assert.Single(request.Source.Exclude)} to {request.Output} every {request.IntervalMs} ms");
        return new CapturesStreamResponse { CaptureId = 7 }.ToByteString();
      }
      if (child.Operation == HostContracts.FilesCapturesMirror.Contract.Id)
      {
        var request = CapturesMirrorRequest.Parser.ParseFrom(child.Payload);
        sent.Add($"mirror {request.Source.Plugin}/{(request.Source.Newest ? "newest " : "")}{Assert.Single(request.Source.Include)} to {request.Output} every {request.IntervalMs} ms");
        return new CapturesMirrorResponse { CaptureId = 8 }.ToByteString();
      }
      if (child.Operation == HostContracts.FilesCapturesStop.Contract.Id)
      {
        sent.Add($"stop {CapturesStopRequest.Parser.ParseFrom(child.Payload).CaptureId}");
        return new CapturesStopResponse
        {
          Artifacts = { new CapturedArtifact { Artifact = "logs/a.log", SizeBytes = 40 } },
          Gaps = { new CaptureGap { Path = "a.log", Offset = 32, Reason = CaptureGapReason.Vanished } },
        }.ToByteString();
      }
      if (child.Operation == HostContracts.EvidenceNotesCreate.Contract.Id)
      {
        // Without an Owner, a Note Belongs to the Calling Plugin's Own Execution.
        var request = NotesCreateRequest.Parser.ParseFrom(child.Payload);
        Assert.Null(request.Owner?.Owner);
        sent.Add($"note {request.Value.Message}");
        var note = new OperatorNote { NoteId = "note", Message = request.Value.Message, CreatedAt = new Timestamp(), Scope = new() { ExecutionId = "run" } };
        return new NotesCreateResponse { Note = note }.ToByteString();
      }
      Assert.EndsWith("Settings/List", child.Operation);
      var interval = new Harmos.SettingValue { Duration = Duration.FromTimeSpan(TimeSpan.FromMilliseconds(250)) };
      return new Harmos.Clients.SettingsListResponse { Value = new() { Values = { ["poll_interval"] = interval } } }.ToByteString();
    }
  }

  public sealed class SoakPlugin : Dokime.Plugin
  {
    public override string Version => "1.0.0";
    public override IReadOnlyList<System.Type> Suites => [typeof(SoakSuite)];
  }

  public sealed class SoakSuite : Suite
  {
    public override IReadOnlyList<System.Type> Templates => [typeof(SoakTestTemplate)];
  }

  public sealed class SoakTestTemplate : TestTemplate
  {
    private Capture? logs;

    [Step("Start")]
    public async Task Start(Context context)
    {
      await context.CopyAsync(Source.Plugin("/etc/device/config.toml"), "config.toml");
      logs = await context.StreamAsync(Source.Host("/var/log/device", include: ["*.log"], exclude: ["old.log"]), "logs");
      await context.MirrorAsync(Source.Plugin("/var/log/device", include: ["*.log"], newest: true), "latest", intervalSetting: "poll_interval");
    }

    [Step("Finish")]
    public async Task Finish(Context context)
    {
      var held = await logs!.StopAsync(context);
      var note = await context.NoteAsync($"{held.Artifacts[0].SizeBytes} B, {held.Gaps[0].Reason} After {held.Gaps[0].Offset} B");
      Assert.Equal("run", note.Execution);
    }
  }
}
