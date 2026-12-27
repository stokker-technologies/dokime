// SPDX-License-Identifier: Apache-2.0

using System.Globalization;
using System.Reflection;
using System.Text.RegularExpressions;
using Google.Protobuf;
using Harmos;

namespace Dokime.Templates;

/// <summary>A declared step or criterion, and the operation its method runs under.</summary>
internal sealed record Member(string Identifier, string Label, MethodInfo Method, OperationPolicy? Policy, bool ReplaySafe, bool Repeatable = false);

/// <summary>
/// A value a criterion judged, as in <c>new Check("Ripple", ripple) { Max = 20, Unit = "mV" }</c> or
/// <c>new Check("Firmware", version) { EqualTo = "1.4.2" }</c>. Limits are inclusive, numbers compare exactly, and a value that is
/// not a number fails.
/// </summary>
public sealed record Check(string Label, object Value)
{
  public object? Min
  {
    get; init;
  }
  public object? Max
  {
    get; init;
  }
  public object? EqualTo
  {
    get; init;
  }
  public string Unit { get; init; } = "";

  internal CriterionCheck ToWire()
  {
    var check = new CriterionCheck { Label = Label, Value = Scalars.Encode(Value), Unit = Unit };
    if (Min is not null)
      check.Min = Scalars.Encode(Min);
    if (Max is not null)
      check.Max = Scalars.Encode(Max);
    if (EqualTo is not null)
      check.Equals_ = Scalars.Encode(EqualTo);
    return check;
  }
}

/// <summary>A case as the host freezes it, with what runs each step and criterion by identifier.</summary>
internal sealed record BoundCase(TestCase Message, IReadOnlyDictionary<string, Func<Context, object?>> Steps, IReadOnlyDictionary<string, Func<Context, object?>> Criteria);

[AttributeUsage(AttributeTargets.Method)]
public sealed class StepAttribute(string label) : Dokime.Operations.PolicyAttribute
{
  public string Label { get; } = label;
  public string? Identifier
  {
    get; set;
  }
  public bool Repeatable
  {
    get; set;
  }
}

[AttributeUsage(AttributeTargets.Method)]
public sealed class CriterionAttribute(string label) : Dokime.Operations.PolicyAttribute
{
  public string Label { get; } = label;
  public string? Identifier
  {
    get; set;
  }
}

internal static class Identifiers
{
  /// <summary>
  /// An identifier under <paramref name="prefix"/>. One already under <paramref name="plugin"/>, or else under the prefix, stays as written.
  /// </summary>
  internal static string Build(string name, string? identifier = null, string prefix = "", bool type = false, string? plugin = null)
  {
    if (identifier is null)
    {
      if (type)
        name = Regex.Replace(name, "(?:TestTemplate|Plugin|Suite)$", "");
      name = Regex.Replace(name, "([A-Z]+)([A-Z][a-z])", "$1_$2");
      name = Regex.Replace(name, "([a-z0-9])([A-Z])", "$1_$2");
      identifier = name.ToLowerInvariant();
    }
    if (string.IsNullOrWhiteSpace(identifier))
      throw new ArgumentException("Build Plugin: Supply a Nonempty Declaration Identifier");
    return prefix.Length == 0 || identifier.StartsWith($"{plugin ?? prefix}.", StringComparison.Ordinal) ? identifier : $"{prefix}.{identifier}";
  }
}

/// <summary>One template bound to its suite: its members under the identifiers the host stores.</summary>
internal sealed class Template
{
  private readonly System.Type author;
  private readonly string plugin;

  internal Template(System.Type type, string suite, string plugin)
  {
    this.plugin = plugin;
    author = type;
    var instance = Create();
    Observers = instance.Observers;
    // Every Sampling Period Opens Its Own Instance, So the List Must Create Them.
    if (Observers.Intersect(Create().Observers, ReferenceEqualityComparer.Instance).Any())
      throw new ArgumentException($"Declare Observers of {type.Name}: Create Each One in the Property, as in Observers => [new RailObserver()]");
    Records = instance.Records;
    Streams = instance.Streams;
    ExecutionDocument = instance.ExecutionDocument;
    CycleDocument = instance.CycleDocument;
    var identifier = Identifiers.Build("", instance.Identifier, suite, plugin: plugin);
    Definition = new TestCaseTemplate { Metadata = new Metadata { Identifier = identifier, Label = instance.Label } };
    if (instance.ParametersType is { } parameters)
      Definition.Parameters.Add(Parameters.Declare(parameters));
    ParametersType = instance.ParametersType;
    var unique = new HashSet<string>(StringComparer.Ordinal);
    foreach (var method in type.GetMethods().OrderBy(method => method.MetadataToken))
    {
      if (method.GetCustomAttribute<StepAttribute>() is { } step)
      {
        ValidateHandler(method, "Task", method.ReturnType == typeof(Task));
        Steps.Add(new Member(Name(method.Name, step.Identifier), step.Label, method, step.Resolve(type)?.ToWire(), step.ReplaySafe, step.Repeatable));
      }
      if (method.GetCustomAttribute<CriterionAttribute>() is { } criterion)
      {
        var answer = method.ReturnType.IsGenericType && method.ReturnType.GetGenericTypeDefinition() == typeof(Task<>) ? method.ReturnType.GenericTypeArguments[0] : null;
        ValidateHandler(method, "Task<bool>, Task<Check> or Task<Check[]>",
          answer is not null && (answer == typeof(bool) || answer == typeof(Check) || answer.IsAssignableTo(typeof(IEnumerable<Check>))));
        Criteria.Add(new Member(Name(method.Name, criterion.Identifier), criterion.Label, method, criterion.Resolve(type)?.ToWire(), criterion.ReplaySafe));
      }
    }

    string Name(string name, string? stated)
    {
      var identity = Identifiers.Build(name, stated, identifier, plugin: plugin);
      return unique.Add(identity) ? identity : throw new ArgumentException($"Build Plugin: Rename Duplicate Declaration {identity}");
    }
  }

  internal TestCaseTemplate Definition
  {
    get;
  }
  internal System.Type? ParametersType
  {
    get;
  }
  internal IReadOnlyList<Observer> Observers
  {
    get;
  }
  internal IReadOnlyList<RecordType> Records
  {
    get;
  }
  internal IReadOnlyList<StreamSource> Streams
  {
    get;
  }
  internal Documents.Document? ExecutionDocument
  {
    get;
  }
  internal Documents.Document? CycleDocument
  {
    get;
  }
  internal List<Member> Steps { get; } = [];
  internal List<Member> Criteria { get; } = [];

  internal TestTemplate Create() => (TestTemplate)Activator.CreateInstance(author)!;

  /// <summary>Builds the case of these parameter values, on an instance no execution shares.</summary>
  internal BoundCase Bind(IEnumerable<KeyValuePair<string, Value>> parameters, StoredNames names)
  {
    var message = new TestCase { Parameters = { parameters.ToDictionary(item => item.Key, item => item.Value.Clone()) } };
    var instance = Create();
    instance.Load(message, execution: false);
    var chosen = instance.Materialize();
    var declared = Stored(Observers.SelectMany(observer => observer.Observed).Select(stream => (StreamSource)stream).Concat(Streams));
    message.Streams.Add(chosen.Streams is null ? declared : Stored(chosen.Streams).Select(stream => declared.Contains(stream) ? stream
      : throw new ArgumentException($"Materialize Stream {stream}: List It on the Template First")));
    var steps = Select("Step", Steps, chosen.Steps?.Select(step => (step.Label, step.Handler, step.Identifier, step.Arguments)));
    var criteria = Select("Criterion", Criteria, chosen.Criteria?.Select(item => (item.Label, item.Handler, item.Identifier, item.Arguments)));
    message.Steps.Add(steps.Select(step => new Dokime.Step
    {
      Metadata = new Metadata { Identifier = step.Identifier, Label = step.Label },
      Operation = step.Declared.Identifier,
      Repeatable = step.Declared.Repeatable
    }));
    message.Criteria.Add(criteria.Select(item => new Dokime.Criterion
    {
      Metadata = new Metadata { Identifier = item.Identifier, Label = item.Label },
      Operation = item.Declared.Identifier
    }));
    return new BoundCase(message, steps.ToDictionary(item => item.Identifier, item => item.Run), criteria.ToDictionary(item => item.Identifier, item => item.Run));

    string[] Stored(IEnumerable<StreamSource> sources) => sources.Select(names.Stored).Distinct().ToArray();
  }

  /// <summary>Builds a frozen case again to run it, refusing one the template no longer builds.</summary>
  internal BoundCase Rebind(TestCase frozen, StoredNames names)
  {
    var bound = Bind(frozen.Parameters, names);
    return bound.Message.Equals(frozen) ? bound : throw new ArgumentException(
      $"Run {Definition.Metadata.Identifier}: Create the Case Again; Its Materialize Method No Longer Builds the Same Case From These Parameters");
  }

  private List<(string Identifier, string Label, Member Declared, Func<Context, object?> Run)> Select(string kind, List<Member> declared,
    IEnumerable<(string Label, Delegate Handler, string? Identifier, Dictionary<string, object?> Arguments)>? chosen)
  {
    var selected = new List<(string Identifier, string Label, Member Declared, Func<Context, object?> Run)>();
    foreach (var (label, method, identifier, arguments) in chosen?.Select(item => (item.Label, item.Handler.Method, item.Identifier, item.Arguments))
      ?? declared.Select(item => (item.Label, item.Method, (string?)null, new Dictionary<string, object?>())))
    {
      var action = $"Materialize {kind} {label}";
      var source = declared.Find(item => item.Method.MethodHandle == method.MethodHandle)
        ?? throw new ArgumentException($"{action}: Pass a Method of {author.Name} Marked [{kind}]");
      var identity = identifier is null ? source.Identifier : Identifiers.Build("", identifier, Definition.Metadata.Identifier, plugin: plugin);
      if (selected.Any(item => item.Identifier == identity))
        throw new ArgumentException($"{action}: Give It an Identifier No Other {kind} of the Case Has, Not {identity}");
      selected.Add((identity, label, source, Call(action, source.Method, arguments)));
    }
    return selected;
  }

  /// <summary>The steps a method runs, for <see cref="FrozenCase.Step"/>.</summary>
  internal string? Operation(Delegate handler) => Steps.Find(item => item.Method.MethodHandle == handler.Method.MethodHandle)?.Identifier;

  /// <summary>Binds the arguments a case states to the parameters its method takes after the context.</summary>
  private static Func<Context, object?> Call(string action, MethodInfo method, Dictionary<string, object?> arguments)
  {
    var parameters = method.GetParameters();
    var stated = parameters.Skip(1).Where(parameter => parameter.ParameterType != typeof(CancellationToken)).ToArray();
    if (arguments.Keys.Except(stated.Select(parameter => parameter.Name)).FirstOrDefault() is { } unknown)
      throw new ArgumentException($"{action}: Pass the Arguments Its Method Takes; {method.Name} Takes No {unknown}");
    foreach (var parameter in stated)
    {
      if (!arguments.TryGetValue(parameter.Name!, out var value))
      {
        if (!parameter.HasDefaultValue)
          throw new ArgumentException($"{action}: Pass the Arguments Its Method Takes; {method.Name} Needs {parameter.Name}");
      }
      else if (value is null ? parameter.ParameterType.IsValueType && Nullable.GetUnderlyingType(parameter.ParameterType) is null
        : !parameter.ParameterType.IsInstanceOfType(value))
        throw new ArgumentException($"{action}: Pass {parameter.Name} as {parameter.ParameterType.Name}, Not {value?.GetType().Name ?? "null"}");
    }
    return context => method.Invoke(context.Instance, BindingFlags.DoNotWrapExceptions, null, parameters.Select((parameter, index) =>
      index == 0 ? context
      : parameter.ParameterType == typeof(CancellationToken) ? context.CancellationToken
      : arguments.TryGetValue(parameter.Name!, out var value) ? value : parameter.DefaultValue).ToArray(), null);
  }

  private static void ValidateHandler(MethodInfo method, string expected, bool returns)
  {
    var parameters = method.GetParameters();
    if (method.IsStatic || !returns || parameters.Length == 0 || parameters[0].ParameterType != typeof(Context))
      throw new ArgumentException($"Declare Template Member {method.Name}: Use an Instance {expected} Method Taking a Context First");
  }
}

/// <summary>Finds the step of a frozen case that an evidence read names.</summary>
internal static class FrozenCase
{
  /// <summary>One step by its identifier within the case, or the only one <paramref name="operation"/> runs.</summary>
  internal static string Step(TestCase testCase, string template, string step, string? operation = null)
  {
    var all = testCase.Steps.Select(item => (Item: item, Local: Local(item.Metadata.Identifier))).ToArray();
    var found = all.Where(item => operation is null ? step == item.Local || step == item.Item.Metadata.Identifier : item.Item.Operation == operation).ToArray();
    if (found.Length == 1)
      return found[0].Item.Metadata.Identifier;
    var choices = string.Join(", ", (found.Length > 0 ? found : all).Select(item => item.Local).DefaultIfEmpty("None"));
    throw new ArgumentException(found.Length > 0
      ? $"Select Step {step}: Several Steps Run It, So Name One by Its Identifier: {choices}"
      : $"Select Step {step}: Name a Step This Case Runs: {choices}");

    string Local(string identifier) => identifier.StartsWith($"{template}.", StringComparison.Ordinal) ? identifier[(template.Length + 1)..] : identifier;
  }
}

/// <summary>The names a plugin stores its streams and records under, by the identifiers its classes state.</summary>
internal sealed class StoredNames(string plugin)
{
  internal Dictionary<string, string> Streams { get; } = new(StringComparer.Ordinal);
  internal Dictionary<string, string> Records { get; } = new(StringComparer.Ordinal);

  internal string Stream(string local) => Streams[local] = Member(local);
  internal string Record(string local) => Records[local] = Member(local);

  /// <summary>The stored name of a stream a template lists.</summary>
  internal string Stored(StreamSource source) => source switch
  {
    Producer producer => Streams[producer.Fed.Identifier],
    PluginStream owned => Streams[owned.Stream.Identifier],
    ExternalStream external => external.Identifier,
    _ => throw new ArgumentException("Declare Streams: List a Producer, a Stream or an Identifier")
  };

  /// <summary>An identifier under this plugin; one that already is stays as written.</summary>
  internal string Member(string local) => Identifiers.Build("", local, plugin);

  /// <summary>Renames what a document reads from this plugin; other plugins' streams and records keep their names.</summary>
  internal T Qualify<T>(T message) where T : IMessage
  {
    switch (message)
    {
      case DataExpression { Stream: { } stream }:
        stream.Identifier = Streams.GetValueOrDefault(stream.Identifier, stream.Identifier);
        break;
      case DataExpression { Record: { } record }:
        record.Identifier = Records.GetValueOrDefault(record.Identifier, record.Identifier);
        break;
      case TransformExpression { At: { } at }:
        at.RecordType = Records.GetValueOrDefault(at.RecordType, at.RecordType);
        break;
      case TransformExpression { KindCase: TransformExpression.KindOneofCase.TimeBetween } transform:
        transform.TimeBetween = Records.GetValueOrDefault(transform.TimeBetween, transform.TimeBetween);
        break;
      case Plot plot:
        for (var index = 0; index < plot.MarkerRecords.Count; index++)
          plot.MarkerRecords[index] = Records.GetValueOrDefault(plot.MarkerRecords[index], plot.MarkerRecords[index]);
        break;
    }
    foreach (var field in message.Descriptor.Fields.InDeclarationOrder())
    {
      if (field.FieldType != Google.Protobuf.Reflection.FieldType.Message)
        continue;
      var value = field.Accessor.GetValue(message);
      if (value is IMessage child)
        Qualify(child);
      else if (value is IEnumerable<IMessage> children)
        foreach (var item in children)
          Qualify(item);
    }
    return message;
  }
}
