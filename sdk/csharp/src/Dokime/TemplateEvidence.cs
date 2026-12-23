/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Clients;
using Google.Protobuf.WellKnownTypes;

namespace Dokime.Templates;

public sealed partial class Context
{
  /// <summary>Adds a note to this execution, written by the plugin.</summary>
  public async Task<Note> NoteAsync(string text, CancellationToken cancellationToken = default)
  {
    // Without an Owner, the Note Belongs to the Calling Plugin's Own Execution.
    var reply = await Host.Evidence.Notes.Create(new(), new()
    {
      Message = text
    }, Client.Identity(null), cancellationToken: cancellationToken);
    return Note.FromWire(reply.Note);
  }

  /// <summary>Attaches bytes or a file, as in
  /// <c>context.ArtifactAsync("scope/burst-01.png", new FileInfo("burst-01.png"), caption: "Load Step at 5 A")</c>.</summary>
  /// <remarks>The folder comes from the name and the type from its extension, unless <paramref name="mime"/> states it. The caption
  /// shows beside the file in the app and the report.</remarks>
  public async Task<Artifact> ArtifactAsync(string name, ArtifactContent content, string mime = "", string caption = "",
    CancellationToken cancellationToken = default)
  {
    var identity = Client.Identity(null);
    var file = await Host.Files.UploadAsync(content, $"execution/{Execution}", identity, cancellationToken);
    var reply = await Host.Content.Artifacts.Create(file, name, mime, new ArtifactScope { ExecutionId = Execution }, identity + "/artifact", caption: caption, cancellationToken: cancellationToken);
    return Artifact.FromWire(reply.Artifact);
  }
  private const int PartBytes = 1024 * 1024;

  /// <summary>Writes samples this step already holds to a stream its template lists and nothing else feeds, as in
  /// <c>context.SampleAsync(rows, interval: TimeSpan.FromMicroseconds(1))</c>.</summary>
  /// <remarks>Only a single row does without <paramref name="interval"/>. <paramref name="start"/> is the first row's time; without it the
  /// last row lands now, or the first follows the stream's last sample if that is later. <paramref name="stream"/> names one returned by
  /// <c>Waveform.Named(...)</c>. A long call is sent in parts; one that is cut short keeps the samples already accepted.</remarks>
  public async Task SampleAsync<T>(IReadOnlyList<T> rows, TimeSpan interval = default, DateTimeOffset? start = null, StreamType<T>? stream = null,
    CancellationToken cancellationToken = default) where T : Stream<T>
  {
    StreamType named = stream is null ? typeof(T) : stream;
    var identity = Plugin.Adapter.Names.Streams.GetValueOrDefault(named.Identifier)
      ?? throw new ArgumentException($"Sample Stream {named.Label}: List It in the Template's Streams");
    if (interval < TimeSpan.Zero)
      throw new ArgumentException($"Sample Stream {identity}: Give a Positive interval Between Rows");
    var intervalNs = interval.Ticks * TimeSpan.NanosecondsPerTick;
    var at = start is null ? null : Timestamp.FromDateTimeOffset(start.Value);
    for (int first = 0, size = rows.Count; first < rows.Count; first += size)
    {
      // A Part Stays Well Within the Host's Message Limit; Rows Above It Halve the Part Until It Fits.
      size = Math.Min(size, rows.Count - first);
      var columns = RowShape<T>.Current.Columns([.. rows.Skip(first).Take(size)]);
      while (columns.Length > PartBytes && size > 1)
      {
        size = (size + 1) / 2;
        columns = RowShape<T>.Current.Columns([.. rows.Skip(first).Take(size)]);
      }
      at = await Host.Evidence.Samples.Append(Execution, identity, (ulong)intervalNs, (ulong)size, (ulong)(rows.Count - first), columns, at,
        Client.Identity(null), cancellationToken: cancellationToken);
      var elapsedNs = size * intervalNs;
      at += new Duration { Seconds = elapsedNs / 1_000_000_000, Nanos = (int)(elapsedNs % 1_000_000_000) };
    }
  }

  public async Task ProgressAsync(ulong completed, ulong total, string label = "", CancellationToken cancellationToken = default)
  {
    var current = await Host.Executions.Progress.Get(cancellationToken: cancellationToken);
    var value = new ExecutionProgressValue { Completed = completed, Total = total, Label = label };
    await Host.Executions.Progress.Set(value, current.Revision, request_id: Client.Identity(null), cancellationToken: cancellationToken);
  }
  public async Task TraceabilityAsync(string identifier, object value, string label = "", string source = "", string unit = "",
    string section = "", CancellationToken cancellationToken = default)
  {
    var current = await Host.Evidence.Traceability.Get(entry: identifier, cancellationToken: cancellationToken);
    var entry = new TraceabilityEntry { Metadata = new Metadata { Identifier = identifier, Label = label }, Value = Scalars.Encode(value), Source = source, Unit = unit, Section = section };
    await Host.Evidence.Traceability.Set(entry, current.Revision, identifier, request_id: Client.Identity(null), cancellationToken: cancellationToken);
  }
  /// <summary>Adds a section to this execution's document, inside <paramref name="section"/> when one is named.</summary>
  public async Task DocumentAsync(Documents.Section part, string section = "", CancellationToken cancellationToken = default) =>
    await Host.Documents.AppendParts(Execution, section, subsection: Plugin.Adapter.Names.Qualify(part.ToMessage()), request_id: Client.Identity(null), cancellationToken: cancellationToken);
  /// <summary>Adds a card to a section of this execution's document.</summary>
  public async Task DocumentAsync(Documents.Card part, string section = "", CancellationToken cancellationToken = default) =>
    await Host.Documents.AppendParts(Execution, section, card: Plugin.Adapter.Names.Qualify(part.ToMessage()), request_id: Client.Identity(null), cancellationToken: cancellationToken);
  public async Task<Environment> EnvironmentAsync(CancellationToken cancellationToken = default)
  {
    var reply = await Host.Backend.Environment(cancellationToken: cancellationToken);
    return new Environment(reply.BackendPid, reply.InStep);
  }
}

public sealed record Environment(uint BackendPid, bool InStep);
