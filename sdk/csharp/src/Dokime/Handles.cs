/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Reflection;
using System.Runtime.CompilerServices;
using Dokime.Clients;
using Dokime.Clients.EvidenceResources;
using Dokime.Plugins;
using Dokime.Templates;
using Google.Protobuf;
using Harmos;

namespace Dokime;

public sealed class Cases
{
  private readonly Client client;
  internal Cases(Client client) => this.client = client;
  /// <summary>Creates one case per parameters value, as in <c>CreateAsync&lt;SweepTestTemplate&gt;([new SweepParameters { Nominal = 12.0 }])</c>.</summary>
  /// <remarks>Without values, the template's own defaults and sweeps decide its cases.</remarks>
  public async Task<IReadOnlyList<Case>> CreateAsync<T>(IReadOnlyList<Parameters>? cases = null, string? plugin = null, string? suite = null,
    string? requestId = null, CancellationToken cancellationToken = default) where T : TestTemplate
  {
    var matches = client.Plugins.Bindings.Where(binding => binding.Type == typeof(T)
      && (plugin is null || binding.Plugin == plugin) && (suite is null || binding.Suite == suite)).ToArray();
    if (matches.Length != 1)
      throw new ArgumentException("Create Cases: Register One Unambiguous Plugin and Suite for This Template");
    if (cases is { Count: 0 })
      throw new ArgumentException("Create Cases: Pass at Least One Parameters Value, or None for the Template's Defaults");
    var binding = matches[0];
    if (cases?.FirstOrDefault(value => value.GetType() != binding.Contract.ParametersType) is { } other)
      throw new ArgumentException($"Create Cases: Pass {binding.Contract.ParametersType?.Name ?? "No Parameters"}, Not {other.GetType().Name}, for {typeof(T).Name}");
    var plan = new SelectionPlan();
    foreach (var stated in cases?.Select(value => value.Write()) ?? [[]])
    {
      var selection = new RegisteredSelection { SuiteId = binding.Suite, TemplateId = binding.Template };
      selection.Parameters.Add(stated.Select(item => new RegisteredSelectionParametersEntry { Key = item.Key, Value = new SelectionValues { Values = { item.Value } } }));
      plan.Selections.Add(selection);
    }
    var reply = await client.Transport.Cases.Create(plan, false, Client.Identity(requestId), client.Options(cancellationToken));
    return reply.Cases.Select(value => new Case(client, value.CaseId, value.Metadata?.Label ?? "", value.SuiteId, value.TemplateId)).ToArray();
  }
  public async Task<Case> GetAsync(string identifier, string cycle = "", CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Cases.Get(identifier, cycle, context: client.Options(cancellationToken));
    var value = reply.Value.Summary;
    return new Case(client, value.CaseId, value.Metadata?.Label ?? "", value.SuiteId, value.TemplateId, cycle, reply.ResolvedAt);
  }
}

public sealed class Case
{
  internal Client Client
  {
    get;
  }
  private readonly string cycle;
  private ReadCut? at;
  internal Case(Client client, string identifier, string label, string suite, string template, string cycle = "", ReadCut? at = null)
  {
    Client = client;
    Identifier = identifier;
    Label = label;
    Suite = suite;
    Template = template;
    this.cycle = cycle;
    this.at = at;
  }
  public string Identifier
  {
    get;
  }
  public string Label
  {
    get; private set;
  }
  public string Suite
  {
    get;
  }
  public string Template
  {
    get;
  }
  public async Task<IReadOnlyDictionary<string, object?>> ParametersAsync(CancellationToken cancellationToken = default)
  {
    if (at is null)
      await RefreshAsync(cancellationToken);
    var reply = await Client.Transport.Cases.Parameters(Identifier, cycle, at, Client.Options(cancellationToken));
    return reply.Parameters.ToDictionary(item => item.Name, item => Scalars.Decode(item.Value));
  }
  public async Task<Case> RefreshAsync(CancellationToken cancellationToken = default)
  {
    var observed = await Client.Cases.GetAsync(Identifier, cycle, cancellationToken);
    Label = observed.Label;
    at = observed.at;
    return this;
  }
}

public sealed class Cycles
{
  private readonly Client client;
  internal Cycles(Client client) => this.client = client;
  public async Task<Cycle> GetAsync(string identifier, CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Cycles.Get(identifier, context: client.Options(cancellationToken));
    return new Cycle(client, reply.Cycle);
  }
  public async IAsyncEnumerable<Cycle> ListAsync(string text = "", int pageSize = 0, [EnumeratorCancellation] CancellationToken cancellationToken = default)
  {
    var page = Paging.Page(pageSize);
    ReadCut? at = null;
    HashSet<string> tokens = [];
    do
    {
      var reply = await client.Transport.Cycles.List(new CycleSelection(), new CycleFilter { Text = text }, new CycleOrder(), at, page, client.Options(cancellationToken));
      at = Paging.Cut(at, reply.ResolvedAt);
      foreach (var value in reply.Cycles)
        yield return new Cycle(client, value);
      page.PageToken = Paging.Token(tokens, reply.NextPageToken);
    } while (page.PageToken.Length > 0);
  }
}

public sealed class Cycle
{
  private readonly Client client;
  private CycleSummary summary;
  internal Cycle(Client client, CycleSummary summary)
  {
    if (string.IsNullOrEmpty(summary?.CycleId))
      throw new InvalidDataException("Read Cycle: Request a Complete Cycle Identity");
    this.client = client;
    this.summary = summary.Clone();
  }
  public string Identifier => summary.CycleId;
  public string Label => summary.Metadata?.Label ?? "";
  public bool Sealed => summary.Sealed;
  public async Task<Execution> ExecutionAsync(Case testCase, string? requestId = null, CancellationToken cancellationToken = default)
  {
    if (testCase.Client != client)
      throw new ArgumentException("Create Execution: Select a Case from This Client");
    var identity = Client.Identity(requestId);
    var reply = await client.Transport.Executions.Create(Identifier,
      [new ExecutionBinding { CaseId = testCase.Identifier, ExecutionId = MutationIdentity.Execution(Identifier, identity) }], client.Operator, identity, client.Options(cancellationToken));
    if (reply.Executions.Count != 1)
      throw new InvalidDataException("Create Execution: Request Exactly One Bound Execution");
    return new Execution(client, reply.Executions[0], this, testCase);
  }
  public async Task<Cycle> RefreshAsync(CancellationToken cancellationToken = default)
  {
    summary = (await client.Cycles.GetAsync(Identifier, cancellationToken)).summary;
    return this;
  }
  public async Task SealAsync(string? requestId = null, CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Cycles.Seal(Identifier, Client.Identity(requestId), client.Options(cancellationToken));
    if (reply.Cycle is not { Sealed: true })
      throw new InvalidDataException("Seal Cycle: Request the Sealed Cycle");
    summary = reply.Cycle.Clone();
  }
  public Task<byte[]> EvidenceAsync(CancellationToken cancellationToken = default) => client.ArchiveAsync(new EvidenceSubject { Cycle = Identifier }, cancellationToken);
  public Task<Note> NoteAsync(string text, string? requestId = null, CancellationToken cancellationToken = default) =>
    client.NoteAsync(Identifier, null, text, requestId, cancellationToken);
  /// <summary>Attaches bytes or a <see cref="FileInfo"/>; its folder comes from the name, and its type from the extension unless stated.</summary>
  public Task<Artifact> ArtifactAsync(string name, ArtifactContent content, string mime = "", string caption = "", string? requestId = null, CancellationToken cancellationToken = default) =>
    client.ArtifactAsync(new ArtifactScope { CycleId = Identifier }, name, content, mime, caption, requestId, cancellationToken);
}

public sealed class Executions
{
  private readonly Client client;
  internal Executions(Client client) => this.client = client;
  public async Task<Execution> GetAsync(string identifier, CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Executions.Get(identifier, context: client.Options(cancellationToken));
    return new Execution(client, reply.Execution);
  }
  public async IAsyncEnumerable<Execution> ListAsync(string? cycle = null, string? template = null, string? state = null, int pageSize = 0,
    [EnumeratorCancellation] CancellationToken cancellationToken = default)
  {
    var selection = new ExecutionSelection();
    if (cycle is not null)
      selection.CycleIds.Add(cycle);
    if (template is not null)
      selection.TemplateIds.Add(template);
    if (state is not null)
      selection.Statuses.Add(state.ToLowerInvariant() switch
      {
        "open" => ExecutionState.Open,
        "closed" => ExecutionState.Closed,
        "sealed" => ExecutionState.Sealed,
        _ => throw new ArgumentException("List Executions: Select Open, Closed or Sealed")
      });
    var page = Paging.Page(pageSize);
    ReadCut? at = null;
    HashSet<string> tokens = [];
    do
    {
      var reply = await client.Transport.Executions.List(cycle ?? "", selection, new ExecutionFilter(), new ExecutionOrder(), at, page, client.Options(cancellationToken));
      at = Paging.Cut(at, reply.ResolvedAt);
      foreach (var value in reply.Executions)
        yield return new Execution(client, value);
      page.PageToken = Paging.Token(tokens, reply.NextPageToken);
    } while (page.PageToken.Length > 0);
  }
}

public sealed class Execution
{
  private readonly Client client;
  private ExecutionDetail detail;
  internal Execution(Client client, ExecutionDetail detail, Cycle? cycle = null, Case? testCase = null)
  {
    if (string.IsNullOrEmpty(detail?.Summary?.ExecutionId) || string.IsNullOrEmpty(detail.CycleId) || string.IsNullOrEmpty(detail.Summary.CaseId))
      throw new InvalidDataException("Read Execution: Request a Complete Execution, Cycle and Case Binding");
    this.client = client;
    this.detail = detail.Clone();
    Cycle = cycle ?? new Cycle(client, new CycleSummary { CycleId = detail.CycleId });
    Case = testCase ?? new Case(client, detail.Summary.CaseId, "", detail.AdmittedSuite?.Identifier ?? "", detail.AdmittedTemplate?.Identifier ?? "", detail.CycleId);
    Observe(detail);
  }
  public string Identifier => detail.Summary.ExecutionId;
  internal Client Client => client;
  public Cycle Cycle
  {
    get;
  }
  public Case Case
  {
    get;
  }
  private void Observe(ExecutionDetail observed)
  {
    if (observed.Summary?.ExecutionId != Identifier || observed.CycleId != Cycle.Identifier || observed.Summary.CaseId != Case.Identifier)
      throw new InvalidDataException("Read Execution: Reconnect; the Host Changed the Bound Execution, Cycle or Case");
    detail = observed.Clone();
  }
  public async Task<Execution> RefreshAsync(CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Executions.Get(Identifier, context: client.Options(cancellationToken));
    Observe(reply.Execution);
    return this;
  }
  public async Task StartAsync(string? requestId = null, CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Executions.Start(Identifier, ExecutionMode.Automatic, client.Operator, Client.Identity(requestId), client.Options(cancellationToken));
    Observe(reply.Execution);
  }
  public async IAsyncEnumerable<Progress> WatchAsync([EnumeratorCancellation] CancellationToken cancellationToken = default)
  {
    await foreach (var frame in Client.ReopenAsync(() => client.Transport.Executions.Progress.Watch(Identifier, context: client.Options(cancellationToken), cancellationToken: cancellationToken), cancellationToken))
    {
      yield return new Progress(frame.Phase, frame.Value?.Completed ?? 0, frame.Value?.Total ?? 0, frame.Value?.Label ?? "", frame.Sealed);
      if (frame.Sealed)
        yield break;
    }
    throw new InvalidDataException("Watch Execution: Reconnect; Observation Ended Without a Sealed Frame");
  }
  public async IAsyncEnumerable<Progress> RunAsync(string? requestId = null, [EnumeratorCancellation] CancellationToken cancellationToken = default)
  {
    await StartAsync(requestId, cancellationToken);
    await foreach (var progress in WatchAsync(cancellationToken))
      yield return progress;
  }
  public async Task StopAsync(string? requestId = null, CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Executions.Stop(Identifier, Client.Identity(requestId), client.Options(cancellationToken));
    Observe(reply.Execution);
  }
  /// <summary>The result so far; an execution that has not ended has none yet and is refused.</summary>
  public async Task<Outcome> OutcomeAsync(CancellationToken cancellationToken = default)
  {
    await RefreshAsync(cancellationToken);
    return Outcome.FromWire(detail.Summary.Outcome ?? throw new InvalidOperationException("Read Outcome: Seal the Execution First"));
  }
  public async Task<Outcome> SealAsync(string? requestId = null, CancellationToken cancellationToken = default)
  {
    var reply = await client.Transport.Executions.Seal(Identifier, Client.Identity(requestId), client.Options(cancellationToken));
    return Outcome.FromWire(reply.Outcome);
  }
  public Task<byte[]> EvidenceAsync(CancellationToken cancellationToken = default) => client.ArchiveAsync(new EvidenceSubject { Execution = Identifier }, cancellationToken);
  public Task<Note> NoteAsync(string text, string? requestId = null, CancellationToken cancellationToken = default) =>
    client.NoteAsync(Cycle.Identifier, Identifier, text, requestId, cancellationToken);
  /// <summary>Attaches bytes or a <see cref="FileInfo"/>; its folder comes from the name, and its type from the extension unless stated.</summary>
  public Task<Artifact> ArtifactAsync(string name, ArtifactContent content, string mime = "", string caption = "", string? requestId = null, CancellationToken cancellationToken = default) =>
    client.ArtifactAsync(new ArtifactScope { ExecutionId = Identifier }, name, content, mime, caption, requestId, cancellationToken);
  /// <summary>The records of one class, as in <c>execution.Records&lt;LoadPoint&gt;()</c>; <paramref name="record"/> names another plugin's.</summary>
  public RecordsReader<T> Records<T>(string? record = null, string? step = null) => new(this, Resolve(names => names.Records, record, () => ((RecordType)typeof(T)).Identifier), step);
  /// <summary>The samples of one stream, as in <c>execution.Samples&lt;Rail&gt;()</c>; <paramref name="stream"/> names another plugin's.</summary>
  public SamplesReader<T> Samples<T>(string? stream = null, IReadOnlyList<string>? fields = null, DateTimeOffset? start = null, DateTimeOffset? end = null) =>
    new(this, Resolve(names => names.Streams, stream, () => ((StreamType)typeof(T)).Identifier), fields, start, end);

  private string Resolve(Func<StoredNames, Dictionary<string, string>> select, string? stated, Func<string> declared)
  {
    var names = client.Plugins.Bindings.Where(binding => binding.Template == Case.Template).Select(binding => select(binding.Names)).ToArray();
    var local = stated ?? declared();
    return names.Length == 1 && names[0].TryGetValue(local, out var identity) ? identity : stated
      ?? throw new ArgumentException($"Read Evidence: Register the Plugin That Declares {local}, or State Its Stored Identifier");
  }

  internal string FrozenStep(string step) => Templates.FrozenCase.Step(detail.Origin.PluginRun.TestCase, Case.Template, step);

  internal async Task PrepareAsync<T>(string identifier, bool stream, CancellationToken cancellationToken)
  {
    if (detail.Schemas is null)
      await RefreshAsync(cancellationToken);
    var schemas = detail.Schemas ?? throw new InvalidDataException("Read Evidence: Refresh an Execution with Frozen Schemas");
    var name = stream ? schemas.Streams.SingleOrDefault(value => value.Stream == identifier)?.MessageName
      : schemas.Records.SingleOrDefault(value => value.RecordType == identifier)?.MessageName;
    if (string.IsNullOrEmpty(name))
      throw new InvalidDataException("Read Evidence: Select a Frozen Message Binding from This Execution");
    var files = await client.Schemas.GetAsync(client.Transport, detail, client.Options(cancellationToken));
    SchemaBinding.Validate<T>(files, name);
  }
}

internal static class Paging
{
  internal static PageRequest Page(int size) => size >= 0 ? new PageRequest { PageSize = (uint)size }
    : throw new ArgumentException("List Resources: Supply a Nonnegative Page Size");
  internal static ReadCut Cut(ReadCut? previous, ReadCut current) => previous is null || previous.Equals(current) ? current
    : throw new InvalidDataException("List Resources: Reconnect; the Retained Read Cut Changed");
  internal static string Token(HashSet<string> tokens, string token) => token.Length == 0 || tokens.Add(token) ? token
    : throw new InvalidDataException("List Resources: Restart the Read; the Host Repeated a Page Token");
  internal static async Task<IReadOnlyList<T>> ReadAsync<T>(IAsyncEnumerable<IReadOnlyList<T>> pages, int limit)
  {
    var rows = new List<T>();
    await foreach (var page in pages)
    {
      rows.AddRange(limit == 0 ? page : page.Take(limit - rows.Count));
      if (limit > 0 && rows.Count == limit)
        break;
    }
    return rows;
  }
}

internal static class MutationIdentity
{
  internal static string Execution(string cycle, string request)
  {
    var namespaceId = new Guid("6ba7b811-9dad-11d1-80b4-00c04fd430c8");
    var prefix = namespaceId.ToByteArray(bigEndian: true);
    var name = System.Text.Encoding.UTF8.GetBytes($"dokime/execution/{cycle}/{request}");
    var hash = System.Security.Cryptography.SHA1.HashData([.. prefix, .. name]);
    hash[6] = (byte)((hash[6] & 15) | 80);
    hash[8] = (byte)((hash[8] & 63) | 128);
    return new Guid(hash.AsSpan(0, 16), bigEndian: true).ToString();
  }
}

internal static class Scalars
{
  internal static Value Encode(object? value) => value switch
  {
    null => new() { Null = new Null() },
    Templates.File file => new() { File = file.Value.Clone() },
    Rational rational => new() { Exact = rational.ToWire() },
    byte[] bytes => new() { Data = ByteString.CopyFrom(bytes) },
    DateTimeOffset at => new() { Datetime = Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(at) },
    bool flag => new() { Boolean = flag },
    string text => new() { Text = text },
    int number => new() { Integer = number },
    long number => new() { Integer = number },
    ulong number => new() { UnsignedInteger = number },
    uint number => new() { UnsignedInteger = number },
    float number => new() { Number = number },
    double number => new() { Number = number },
    Int128 number => Encode(new Rational((System.Numerics.BigInteger)number, 1)),
    UInt128 number => Encode(new Rational((System.Numerics.BigInteger)number, 1)),
    System.Collections.IEnumerable items => new() { List = new ValueList { Values = { items.Cast<object?>().Select(Encode) } } },
    _ => throw new ArgumentException("Set Parameter: Supply a Supported Scalar Value")
  };
  internal static object? Decode(Value value) => value.KindCase switch
  {
    Value.KindOneofCase.Null => null,
    Value.KindOneofCase.File => new Templates.File(value.File),
    Value.KindOneofCase.Data => value.Data.ToByteArray(),
    Value.KindOneofCase.Datetime => value.Datetime.ToDateTimeOffset(),
    Value.KindOneofCase.List => value.List.Values.Select(Decode).ToArray(),
    Value.KindOneofCase.Exact => new Rational(System.Numerics.BigInteger.Parse(value.Exact.Numerator) * (value.Exact.Negative ? -1 : 1), System.Numerics.BigInteger.Parse(value.Exact.Denominator)),
    Value.KindOneofCase.Boolean => value.Boolean,
    Value.KindOneofCase.Text => value.Text,
    Value.KindOneofCase.Integer => value.Integer,
    Value.KindOneofCase.UnsignedInteger => value.UnsignedInteger,
    Value.KindOneofCase.Number => value.Number,
    _ => throw new InvalidDataException("Read Parameter: Request a Supported Scalar Value")
  };
}
