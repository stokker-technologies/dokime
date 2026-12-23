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
using static Stories.Integration.AuthorDeclaresAMeasurement;

namespace Stories.Integration;

public sealed class AuthorFollowsDeviceFiles
{
  [Fact]
  public async Task ATextObserverSearchesEachCompleteLineAcrossSamplingPeriods()
  {
    await using var server = await PluginServer.StartAsync(new ObserverPlugin<DeviceLog>());
    var calls = new List<string>();
    var matches = new List<string>();
    // Lines Split per File; a Partial Line or Character Waits for the Rest, and a Truncation Drops the Partial Line.
    var reads = new Queue<FollowedChunk[]>(
    [
      [Chunk("a.log", "Booting\r\nFAULT E1 on pump\nFAULT E"u8), Chunk("b.log", [.. "Temp 21 "u8, 0xC2])],
      [Chunk("a.log", "2\n"u8), Chunk("b.log", [0xB0, .. "C "u8, 0xFF, (byte)'\n'])],
      [Chunk("a.log", "FAULT E3"u8)],
      [Chunk("a.log", "FAULT E4\n"u8, truncated: true)],
    ]);

    Assert.Equal([2, 2, 0, 1], await Hits(4));
    Assert.Equal(
    [
      "boot|a.log|Booting|",
      "fault|a.log|FAULT E1 on pump|code=E1,unit=pump",
      "fault|a.log|FAULT E2|code=E2",
      "temperature|b.log|Temp 21 \u00B0C \uFFFD|value=21 \u00B0C \uFFFD",
      "fault|a.log|FAULT E4|code=E4",
    ], matches);
    // The Next Period's First Sample Closes the Follow the Ended One Left.
    Assert.Equal([0], await Hits(1));
    Assert.Equal(["open /var/log/device/*.log", "close 1", "open /var/log/device/*.log"], calls);

    async Task<IEnumerable<long>> Hits(ulong samples)
    {
      var columns = await server.Wire.WindowAsync("observer.device_log", "execution", new Timestamp { Seconds = 123 }, new Duration { Seconds = 1 }, samples, Answer);
      var input = columns.CreateCodedInput();
      var hits = new Google.Protobuf.Collections.RepeatedField<long>();
      hits.AddEntriesFrom(input, FieldCodec.ForInt64(input.ReadTag()));
      return hits;
    }
    ByteString Answer(Wire.Child child)
    {
      if (child.Operation == HostContracts.FilesFollowsOpen.Contract.Id)
      {
        var source = FollowsOpenRequest.Parser.ParseFrom(child.Payload).Source;
        calls.Add($"open {source.Plugin}/{Assert.Single(source.Include)}");
        return new FollowsOpenResponse { FollowId = (ulong)calls.Count(call => call.StartsWith("open", StringComparison.Ordinal)) }.ToByteString();
      }
      if (child.Operation == HostContracts.FilesFollowsRead.Contract.Id)
        return new FollowsReadResponse { Chunks = { reads.TryDequeue(out var chunks) ? chunks : [] } }.ToByteString();
      if (child.Operation == HostContracts.FilesFollowsClose.Contract.Id)
      {
        calls.Add($"close {FollowsCloseRequest.Parser.ParseFrom(child.Payload).FollowId}");
        return new FollowsCloseResponse().ToByteString();
      }
      if (child.Operation == HostContracts.EvidenceRecordsAppend.Contract.Id)
      {
        var record = RecordsAppendRequest.Parser.ParseFrom(child.Payload);
        Assert.Equal("observer.device_log.match", record.Kind);
        IMessage<LogMatch> row = new LogMatch();
        var match = (LogMatch)row.Descriptor.Parser.ParseFrom(record.Payload);
        matches.Add($"{match.Pattern}|{match.File}|{match.Line}|{string.Join(',', match.Groups.OrderBy(group => group.Key).Select(group => $"{group.Key}={group.Value}"))}");
        return new RecordsAppendResponse().ToByteString();
      }
      Assert.Equal("harmos.plugin.v1.Time/Get", child.Operation);
      return new Harmos.Clients.TimeGetResponse { Now = new Timestamp { Seconds = 123 } }.ToByteString();
    }
  }

  [Fact]
  public async Task ABinaryObserverReadsItsFilesNewBytes()
  {
    await using var server = await PluginServer.StartAsync(new ObserverPlugin<DumpObserver>());
    var columns = await server.Wire.WindowAsync("observer.fan", "execution", new Timestamp { Seconds = 123 }, new Duration { Seconds = 1 }, 1, child =>
      child.Operation == HostContracts.FilesFollowsOpen.Contract.Id ? new FollowsOpenResponse { FollowId = 1 }.ToByteString()
        : new FollowsReadResponse { Chunks = { Chunk("new.bin", [0, 1, 2]), Chunk("new.bin", [3]) } }.ToByteString());
    var input = columns.CreateCodedInput();
    var sizes = new Google.Protobuf.Collections.RepeatedField<double>();
    sizes.AddEntriesFrom(input, FieldCodec.ForDouble(input.ReadTag()));
    Assert.Equal([4.0], sizes);
  }

  [Fact]
  public void APatternThatDoesNotCompileAndSeveralBinaryFilesAreRefusedAtLoad()
  {
    Assert.StartsWith("Declare Text Observer BrokenLog: Supply a Valid Regular Expression for open: ", Refused<BrokenLog>());
    Assert.Equal("Declare Binary Observer SeveralObserver: Give It One File, a Path Without include or newest With One include", Refused<SeveralObserver>());

    static string Refused<TObserver>() where TObserver : Observer, new() => Assert.Throws<ArgumentException>(() => new ObserverPlugin<TObserver>().Adapter.Build()).Message;
  }

  private static FollowedChunk Chunk(string path, ReadOnlySpan<byte> data, bool truncated = false)
  {
    var chunk = new FollowedChunk { Path = path, Data = ByteString.CopyFrom(data) };
    if (truncated)
      chunk.Change = CaptureGapReason.Truncated;
    return chunk;
  }

  public sealed class DeviceLog : TextObserver<DeviceLog>
  {
    public override Source Source => Source.Plugin("/var/log/device", include: ["*.log"]);
    public override IReadOnlyDictionary<string, string> Patterns => new Dictionary<string, string>
    {
      ["fault"] = @"FAULT (?<code>\w+)(?: on (?<unit>\w+))?",
      ["boot"] = "^Booting$",
      ["temperature"] = "Temp (?<value>.+)",
    };
  }

  public sealed class BrokenLog : TextObserver<BrokenLog>
  {
    public override Source Source => Source.Plugin("/var/log/device.log");
    public override IReadOnlyDictionary<string, string> Patterns => new Dictionary<string, string> { ["open"] = "(" };
  }

  public sealed class DumpObserver : BinaryObserver<Fan>
  {
    public override Source Source => Source.Plugin("/var/trace", include: ["*.bin"], newest: true);
    public override Task<Fan> SampleAsync(Dokime.Operations.Context context, byte[] data, CancellationToken cancellationToken = default) =>
      Task.FromResult(new Fan { Speed = data.Length });
  }

  public sealed class SeveralObserver : BinaryObserver<Fan>
  {
    public override Source Source => Source.Plugin("/var/trace", include: ["*.bin"]);
    public override Task<Fan> SampleAsync(Dokime.Operations.Context context, byte[] data, CancellationToken cancellationToken = default) =>
      Task.FromResult(new Fan());
  }
}
