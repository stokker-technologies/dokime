/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Clients;

namespace Dokime.Templates;

public sealed partial class Context
{
  public Task<Note> NoteAsync(string text, CancellationToken cancellationToken = default) =>
    throw new InvalidOperationException("Attach Execution Note: Publish the Plugin Notes/Create Admission Contract and Regenerate Bindings");

  public async Task<Artifact> ArtifactAsync(string name, byte[] data, string mime = "application/octet-stream",
    CancellationToken cancellationToken = default)
  {
    var identity = Client.Identity(null);
    var file = await FileTransfers.UploadBytesAsync(Host.Files, data, identity, cancellationToken);
    var reply = await Host.Content.Artifacts.Create(file, name, mime, new ArtifactScope { ExecutionId = Execution }, identity + "/artifact", cancellationToken: cancellationToken);
    return Artifact.FromWire(reply.Artifact);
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
