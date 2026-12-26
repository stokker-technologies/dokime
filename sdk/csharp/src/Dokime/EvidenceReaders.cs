// SPDX-License-Identifier: Apache-2.0

using System.Runtime.CompilerServices;
using System.Text.RegularExpressions;
using Dokime.Clients.EvidenceResources;
using Dokime.Plugins;
using Google.Protobuf;
using Google.Protobuf.Reflection;
using Google.Protobuf.WellKnownTypes;
using Harmos;

namespace Dokime;

public sealed class RecordsReader<T>
{
  private readonly Execution execution;
  private readonly string identifier;
  private readonly string? step;
  private ReadCut? at;
  internal RecordsReader(Execution execution, string identifier, string? step)
  {
    ArgumentException.ThrowIfNullOrWhiteSpace(identifier);
    this.execution = execution;
    this.identifier = identifier;
    this.step = step;
  }
  private async Task<RecordsListResponse> PageAsync(PageRequest page, CancellationToken cancellationToken)
  {
    await execution.PrepareAsync<T>(identifier, false, cancellationToken);
    var reply = await execution.Client.Transport.Evidence.Records.List(identifier, [], new Window(), EvidenceSelection.Of(step is null ? "" : execution.FrozenStep(step), execution.Identifier), false,
      at, page, execution.Client.Options(cancellationToken));
    at = Paging.Cut(at, reply.ResolvedAt);
    return reply;
  }
  private RecordRow<T> Decode(CapturedRecord value)
  {
    if (value.RecordType != identifier || value.Scope?.ExecutionId != execution.Identifier)
      throw new InvalidDataException("Read Records: Select Records from the Bound Execution and Record Type");
    return new RecordRow<T>(value.RecordId, value.Sequence, EvidenceTime.Nanoseconds(value.Timestamp), EvidenceTime.Nanoseconds(value.ReceivedAt),
      value.RecordType, value.SchemaVersion, value.Source, Payload<T>.Unpack(value.Payload));
  }
  public async IAsyncEnumerable<IReadOnlyList<RecordRow<T>>> PagesAsync(int pageSize = 0, [EnumeratorCancellation] CancellationToken cancellationToken = default)
  {
    var page = Paging.Page(pageSize);
    HashSet<string> tokens = [];
    do
    {
      var reply = await PageAsync(page, cancellationToken);
      yield return reply.Records.Select(Decode).ToArray();
      page.PageToken = Paging.Token(tokens, reply.NextPageToken);
    } while (page.PageToken.Length > 0);
  }
  /// <summary>The Selected Rows in Order; Without a Limit, Every One Is Read Into Memory, and PagesAsync Reads Them in Parts.</summary>
  public Task<IReadOnlyList<RecordRow<T>>> ReadAsync(int limit = 0, CancellationToken cancellationToken = default) =>
    Paging.ReadAsync(PagesAsync(limit, cancellationToken), limit);
  public async Task<ulong> CountAsync(CancellationToken cancellationToken = default) =>
    (await PageAsync(new PageRequest { PageSize = 1 }, cancellationToken)).Count;
  public async Task<T> LastAsync(CancellationToken cancellationToken = default)
  {
    var reply = await PageAsync(new PageRequest { PageSize = 1 }, cancellationToken);
    if (reply.Last is null)
      throw new InvalidOperationException("Read Last Record: Capture a Record Before Reading It");
    return Decode(reply.Last).Value;
  }
}

public sealed class SamplesReader<T>
{
  private readonly Execution execution;
  private readonly string identifier;
  private readonly IReadOnlyList<string> fields;
  private readonly Window between;
  private ReadCut? at;
  internal SamplesReader(Execution execution, string identifier, IReadOnlyList<string>? fields, DateTimeOffset? start, DateTimeOffset? end)
  {
    ArgumentException.ThrowIfNullOrWhiteSpace(identifier);
    this.execution = execution;
    this.identifier = identifier;
    this.fields = fields?.ToArray() ?? [];
    between = new Window
    {
      Start = start is null ? null : Timestamp.FromDateTimeOffset(start.Value),
      End = end is null ? null : Timestamp.FromDateTimeOffset(end.Value)
    };
  }
  private async Task<SamplesListResponse> PageAsync(PageRequest page, bool latest, CancellationToken cancellationToken)
  {
    await execution.PrepareAsync<T>(identifier, true, cancellationToken);
    var reply = await execution.Client.Transport.Evidence.Samples.List(new EvidenceScope { ExecutionId = execution.Identifier }, [identifier], [],
      fields, [], [], between, latest, at, page, execution.Client.Options(cancellationToken));
    at = Paging.Cut(at, reply.ResolvedAt);
    return reply;
  }
  private SampleRow<T> Decode(TelemetrySample raw)
  {
    if (raw.Stream != identifier || raw.Scope?.ExecutionId != execution.Identifier)
      throw new InvalidDataException("Read Samples: Select Samples from the Bound Execution and Stream");
    return new SampleRow<T>(raw.SampleId, raw.Sequence, EvidenceTime.Nanoseconds(raw.Timestamp), EvidenceTime.Nanoseconds(raw.ReceivedAt), raw.Stream,
      raw.SchemaVersion, raw.Source, Payload<T>.Unpack(raw.Payload), raw.Values.Values.ToDictionary(item => item.Key, item => Scalars.Decode(item.Value)));
  }
  public async IAsyncEnumerable<IReadOnlyList<SampleRow<T>>> PagesAsync(int pageSize = 0, [EnumeratorCancellation] CancellationToken cancellationToken = default)
  {
    var page = Paging.Page(pageSize);
    HashSet<string> tokens = [];
    do
    {
      var reply = await PageAsync(page, false, cancellationToken);
      yield return reply.Samples.Select(Decode).ToArray();
      page.PageToken = Paging.Token(tokens, reply.NextPageToken);
    } while (page.PageToken.Length > 0);
  }
  /// <summary>The Selected Samples in Order; Without a Limit, Every One Is Read Into Memory, and PagesAsync Reads Them in Parts.</summary>
  public Task<IReadOnlyList<SampleRow<T>>> ReadAsync(int limit = 0, CancellationToken cancellationToken = default) =>
    Paging.ReadAsync(PagesAsync(limit, cancellationToken), limit);
  public async Task<ulong> CountAsync(CancellationToken cancellationToken = default)
  {
    if (between.Start is null && between.End is null)
    {
      await execution.PrepareAsync<T>(identifier, true, cancellationToken);
      return await execution.Client.Transport.Evidence.Samples.Count(execution.Identifier, identifier, "", execution.Client.Options(cancellationToken));
    }
    // The Host Counts a Whole Stream; a Time Window Is Counted From Its Pages.
    var count = 0UL;
    await foreach (var rows in PagesAsync(cancellationToken: cancellationToken))
      count += (ulong)rows.Count;
    return count;
  }
  /// <summary>The newest selected sample's row.</summary>
  public async Task<T> LastAsync(CancellationToken cancellationToken = default)
  {
    var reply = await PageAsync(new PageRequest { PageSize = 1 }, true, cancellationToken);
    if (reply.Samples.Count == 0)
      throw new InvalidOperationException("Read Last Sample: Capture a Sample Before Reading It");
    return Decode(reply.Samples[^1]).Value;
  }
}

internal static class SchemaBinding
{
  internal static void Validate<T>(FileDescriptorSet files, string name)
  {
    var declared = Payload<T>.Descriptor;
    var frozen = Find(files, name);
    if (declared.FullName != name || frozen is null || !Normalize(frozen).Equals(Normalize(declared.ToProto())))
      throw new InvalidDataException("Decode Evidence: Use the Payload Type Matching the Frozen Message Binding");
  }
  private static DescriptorProto? Find(FileDescriptorSet files, string name)
  {
    var pending = files.File.SelectMany(file => file.MessageType.Select(message => (Name: $"{file.Package}.{message.Name}", Message: message))).ToList();
    for (var index = 0; index < pending.Count; index++)
    {
      var item = pending[index];
      if (item.Name == name)
        return item.Message;
      pending.AddRange(item.Message.NestedType.Select(message => ($"{item.Name}.{message.Name}", message)));
    }
    return null;
  }
  private static DescriptorProto Normalize(DescriptorProto input)
  {
    var value = input.Clone();
    var pending = new List<DescriptorProto> { value };
    for (var index = 0; index < pending.Count; index++)
    {
      foreach (var field in pending[index].Field)
        if (field.JsonName.Length == 0)
          field.JsonName = Regex.Replace(field.Name, "_([a-z])", match => match.Groups[1].Value.ToUpperInvariant());
      pending.AddRange(pending[index].NestedType);
    }
    return value;
  }
}
