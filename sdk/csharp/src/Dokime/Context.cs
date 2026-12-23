// SPDX-License-Identifier: Apache-2.0

using Dokime.Clients.EvidenceResources;
using Google.Protobuf;
using Dokime.Plugins;

namespace Dokime.Templates;

/// <summary>One step, criterion or lifecycle call of an execution.</summary>
public sealed partial class Context : Dokime.Operations.Context
{
  private readonly Template template;

  internal Context(Dokime.Plugin plugin, Harmos.Plugins.Context transport, Template template, BoundCase bound, TestTemplate instance, Termination? termination = null) : base(plugin, transport)
  {
    this.template = template;
    Case = bound;
    Instance = instance;
    Termination = termination;
  }

  internal BoundCase Case
  {
    get;
  }
  internal TestTemplate Instance
  {
    get;
  }
  public string Execution => Transport.Scope();
  private protected override string Scope => Execution;
  public Termination? Termination
  {
    get;
  }

  /// <summary>The records of one class this execution holds, as in <c>context.Records&lt;LoadPoint&gt;()</c>.</summary>
  public RecordsQuery<T> Records<T>(RecordType<T>? record = null) where T : Record<T> => new(this, Stored(record), "");
  /// <summary>The records one step wrote, as in <c>context.Records&lt;LoadPoint&gt;(step: Sweep)</c>.</summary>
  public RecordsQuery<T> Records<T>(Delegate step, RecordType<T>? record = null) where T : Record<T> => new(this, Stored(record), Frozen(step));
  /// <summary>The records of one of several steps a method runs, as in <c>context.Records&lt;LoadPoint&gt;(step: "channel_2")</c>.</summary>
  public RecordsQuery<T> Records<T>(string step, RecordType<T>? record = null) where T : Record<T> => new(this, Stored(record), Frozen(step));

  /// <summary>The samples this execution saved of one stream, as in <c>context.Samples&lt;Rail&gt;().CountAsync()</c>.</summary>
  public SamplesSelection Samples<T>(StreamType<T>? stream = null) where T : Stream<T> => new(this, Stored(stream), "");
  /// <summary>The samples one step captured, as in <c>context.Samples&lt;Rail&gt;(step: Sweep)</c>.</summary>
  public SamplesSelection Samples<T>(Delegate step, StreamType<T>? stream = null) where T : Stream<T> => new(this, Stored(stream), Frozen(step));
  /// <summary>The samples one of several steps a method runs captured, as in <c>context.Samples&lt;Rail&gt;(step: "channel_2")</c>.</summary>
  public SamplesSelection Samples<T>(string step, StreamType<T>? stream = null) where T : Stream<T> => new(this, Stored(stream), Frozen(step));

  /// <summary>Statistics over one captured field, as in <c>context.StatisticsAsync(Rail.Field(row => row.Voltage))</c>.</summary>
  /// <exception cref="InvalidOperationException">The field has no values; ask <c>Samples</c> for the count where a stream may be empty.</exception>
  public Task<Statistics<T>> StatisticsAsync<T>(Documents.FieldExpression<T> field, CancellationToken cancellationToken = default) where T : struct, System.Numerics.INumber<T> => SummarizeAsync(field, "", cancellationToken);
  /// <summary>Statistics over the samples one step captured, as in <c>context.StatisticsAsync(field, step: Sweep)</c>.</summary>
  public Task<Statistics<T>> StatisticsAsync<T>(Documents.FieldExpression<T> field, Delegate step, CancellationToken cancellationToken = default) where T : struct, System.Numerics.INumber<T> => SummarizeAsync(field, Frozen(step), cancellationToken);
  /// <summary>Statistics over one of several steps a method runs, as in <c>context.StatisticsAsync(field, step: "channel_2")</c>.</summary>
  public Task<Statistics<T>> StatisticsAsync<T>(Documents.FieldExpression<T> field, string step, CancellationToken cancellationToken = default) where T : struct, System.Numerics.INumber<T> => SummarizeAsync(field, Frozen(step), cancellationToken);

  private async Task<Statistics<T>> SummarizeAsync<T>(Documents.FieldExpression<T> field, string step, CancellationToken cancellationToken) where T : struct, System.Numerics.INumber<T>
  {
    var read = field.Message.Stream ?? throw new ArgumentException("Read Statistics: Pass a Stream's Field as Declared, Such as Rail.Field(row => row.Voltage)");
    var reply = await Host.Evidence.Statistics(Stored(read.Identifier), [], new Dokime.Window(), [], read.Field, step, cancellationToken: cancellationToken);
    if (reply.Statistics.Count == 0)
      throw new InvalidOperationException($"Read Statistics: {read.Identifier}.{read.Field} Has No Values{(step.Length > 0 ? $" in Step {step}" : "")}; Ask Samples(...).CountAsync() First Whether There Are Any");
    return new(reply.Statistics);
  }

  private string Stored(string stream) => Plugin.Adapter.Names.Streams.GetValueOrDefault(stream, stream);
  private string Stored<T>(StreamType<T>? stream) where T : Stream<T> => Stored((stream ?? (StreamType)typeof(T)).Identifier);
  private string Frozen(string step) => FrozenCase.Step(Case.Message, template.Definition.Metadata.Identifier, step);
  private string Frozen(Delegate step) => FrozenCase.Step(Case.Message, template.Definition.Metadata.Identifier, step.Method.Name, template.Operation(step) ?? "");

  public Task<string> PromptAsync(string text, string[]? choices = null, CancellationToken cancellationToken = default) => AskAsync(new PromptDeclaration(text, choices), false, cancellationToken);

  public Task<string> PromptAsync(PromptDeclaration declaration, CancellationToken cancellationToken = default) => AskAsync(declaration, true, cancellationToken);
  public Task<string> PromptAsync(Prompt definition, CancellationToken cancellationToken = default) => AskAsync(new PromptDeclaration(definition), false, cancellationToken);

  private async Task<string> AskAsync(PromptDeclaration declaration, bool declared, CancellationToken cancellationToken)
  {
    var identity = declared ? template.Resolve(declaration, Instance) : Identifiers.Build("question", prefix: template.Definition.Metadata.Identifier);
    var definition = declaration.Definition.Clone();
    definition.Metadata ??= new Metadata();
    definition.Metadata.Identifier = identity;
    if (declared)
    {
      definition.OwnerSuite = template.OwnerSuite;
      definition.Template = template.Definition.Metadata.Identifier;
    }
    var response = await Host.Prompts.Create(identity, declared ? identity : "", new Dictionary<string, Value>(), definition, cancellationToken: cancellationToken);
    if (!response.Accepted)
      throw new ArgumentException("Create Prompt: Choose an Accepted Operator Answer");
    return definition.Actions.FirstOrDefault(action => action.Identifier == response.Action)?.Label
        ?? throw new ArgumentException("Read Prompt Answer: Choose One of the Declared Actions");
  }

  public async Task LogAsync(string message, Severity severity = Severity.Info,
      Dokime.Operations.OperationPolicy? policy = null, CancellationToken cancellationToken = default)
  {
    var at = await new Harmos.Plugins.HostRoot(Transport).Time.Get(policy?.ToWire(), cancellationToken);
    await Host.Evidence.Logs.Append(Execution, severity, message, at, Client.Identity(null), policy?.ToWire(), cancellationToken);
  }
}

/// <summary>The samples a running execution has saved of one stream, over the whole run or one step.</summary>
public sealed class SamplesSelection
{
  private readonly Context context;
  private readonly string stream;
  private readonly string step;

  internal SamplesSelection(Context context, string stream, string step)
  {
    this.context = context;
    this.stream = stream;
    this.step = step;
  }

  public Task<ulong> CountAsync(CancellationToken cancellationToken = default) =>
    context.Host.Evidence.Samples.Count(context.Execution, stream, step, cancellationToken: cancellationToken);
}

/// <summary>The total of a field's values, 128 bits wide for whole numbers, so it stays exact however long the run.</summary>
public static class StatisticsTotals
{
  extension(Statistics<int> statistics)
  {
    /// <summary>The exact total.</summary>
    public Int128 Sum => statistics.Total<Int128>();
  }
  extension(Statistics<long> statistics)
  {
    /// <summary>The exact total.</summary>
    public Int128 Sum => statistics.Total<Int128>();
  }
  extension(Statistics<uint> statistics)
  {
    /// <summary>The exact total.</summary>
    public UInt128 Sum => statistics.Total<UInt128>();
  }
  extension(Statistics<ulong> statistics)
  {
    /// <summary>The exact total.</summary>
    public UInt128 Sum => statistics.Total<UInt128>();
  }
  extension(Statistics<float> statistics)
  {
    /// <summary>The total.</summary>
    public double Sum => statistics.Total<double>();
  }
  extension(Statistics<double> statistics)
  {
    /// <summary>The total.</summary>
    public double Sum => statistics.Total<double>();
  }
}

public sealed class RecordsQuery<T> where T : Record<T>
{
  private readonly Context context;
  private readonly string identifier;
  private readonly string step;

  internal RecordsQuery(Context context, string identifier, string step)
  {
    this.context = context;
    this.identifier = identifier;
    this.step = step;
  }

  public async Task<T> LastAsync(CancellationToken cancellationToken = default)
  {
    var response = await context.Host.Evidence.Records.List(identifier, [], new Dokime.Window(), EvidenceSelection.Of(step), false, cancellationToken: cancellationToken);
    if (response.Last is null)
      throw new InvalidOperationException("Read Last Record: Capture a Record Before Reading It");
    return Payload<T>.Unpack(response.Last.Payload);
  }
}
