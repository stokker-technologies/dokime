// SPDX-License-Identifier: Apache-2.0

using System.Globalization;
using System.Reflection;
using System.Text.RegularExpressions;
using Google.Protobuf;
using Harmos;

namespace Dokime.Templates;

internal sealed record Step(string Label, Func<Context, Task> Run, OperationPolicy? Policy = null, bool ReplaySafe = false, bool Repeatable = false);
internal sealed record Criterion(string Label, Func<Context, Task<bool>> Evaluate, OperationPolicy? Policy = null, bool ReplaySafe = false);

public sealed class PromptDeclaration
{
  public PromptDeclaration(string text, string[]? choices = null, string? identifier = null, string label = "")
  {
    Identifier = identifier;
    Definition = new Prompt
    {
      Message = text,
      Archetype = PromptArchetype.Choice,
      Metadata = new Metadata { Label = label.Length == 0 ? text : label },
    };
    var actions = choices is { Length: > 0 } ? choices : ["OK"];
    if (actions.Distinct(StringComparer.Ordinal).Count() != actions.Length)
      throw new ArgumentException("Declare Prompt: Supply Distinct Choice Labels");
    foreach (var (choice, index) in actions.Select((choice, index) => (choice, index)))
      Definition.Actions.Add(new PromptAction { Identifier = index.ToString(CultureInfo.InvariantCulture), Label = choice });
  }

  public PromptDeclaration(Prompt definition, string? identifier = null)
  {
    Definition = definition.Clone();
    Identifier = identifier ?? (definition.Metadata?.Identifier is { Length: > 0 } identity ? identity : null);
  }

  public string? Identifier
  {
    get;
  }
  internal Prompt Definition
  {
    get;
  }
}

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
  internal static string Build(string name, string? identifier = null, string prefix = "", bool type = false)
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
    return prefix.Length == 0 ? identifier : $"{prefix}.{identifier}";
  }
}

/// <summary>One template bound to its suite: its members under the identifiers the host stores.</summary>
internal sealed class Template
{
  private readonly System.Type author;
  private readonly Dictionary<object, string> identifiers = [];

  internal Template(System.Type type, string suite)
  {
    author = type;
    OwnerSuite = suite;
    var instance = Create();
    Observers = instance.Observers;
    // Every Sampling Period Opens Its Own Instance, So the List Must Create Them.
    if (Observers.Intersect(Create().Observers, ReferenceEqualityComparer.Instance).Any())
      throw new ArgumentException($"Declare Observers of {type.Name}: Create Each One in the Property, as in Observers => [new RailObserver()]");
    Records = instance.Records;
    Streams = instance.Streams;
    ExecutionDocument = instance.ExecutionDocument;
    CycleDocument = instance.CycleDocument;
    var identifier = Identifiers.Build("", instance.Identifier, suite);
    Definition = new TestCaseTemplate { Metadata = new Metadata { Identifier = identifier, Label = instance.Label } };
    if (instance.ParametersType is { } parameters)
      Definition.Parameters.Add(Parameters.Declare(parameters));
    ParametersType = instance.ParametersType;
    var unique = new HashSet<string>(StringComparer.Ordinal);
    foreach (var method in type.GetMethods().OrderBy(method => method.MetadataToken))
    {
      if (method.GetCustomAttribute<StepAttribute>() is { } step)
      {
        ValidateHandler(method, typeof(Task));
        var declaration = new Step(step.Label, context => (Task)Invoke(method, context)!, Policy: step.Resolve(type)?.ToWire(),
          ReplaySafe: step.ReplaySafe, Repeatable: step.Repeatable);
        Steps.Add(declaration);
        Bind(method.Name, step.Identifier, declaration, method);
      }
      if (method.GetCustomAttribute<CriterionAttribute>() is { } criterion)
      {
        ValidateHandler(method, typeof(Task<bool>));
        var declaration = new Criterion(criterion.Label, context => (Task<bool>)Invoke(method, context)!, criterion.Resolve(type)?.ToWire(), criterion.ReplaySafe);
        Criteria.Add(declaration);
        Bind(method.Name, criterion.Identifier, declaration, method);
      }
    }
    foreach (var field in type.GetFields(BindingFlags.Instance | BindingFlags.Static | BindingFlags.Public))
      if (field.GetValue(instance) is PromptDeclaration prompt)
      {
        Prompts.Add(prompt);
        Bind(field.Name, prompt.Identifier, prompt, field);
      }

    void Bind(string name, string? stated, object declaration, MemberInfo member)
    {
      var identity = Identifiers.Build(name, stated, identifier);
      if (!unique.Add(identity))
        throw new ArgumentException($"Build Plugin: Rename Duplicate Declaration {identity}");
      identifiers.Add(declaration, identity);
      identifiers.TryAdd(member, identity);
    }
  }

  internal string OwnerSuite
  {
    get;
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
  internal List<Step> Steps { get; } = [];
  internal List<Criterion> Criteria { get; } = [];
  internal List<PromptDeclaration> Prompts { get; } = [];

  internal TestTemplate Create() => (TestTemplate)Activator.CreateInstance(author)!;

  /// <summary>The identifier of one of this template's own steps, criteria or prompts.</summary>
  internal string Resolve(object declaration, object? instance = null)
  {
    if (declaration is Delegate handler)
      declaration = handler.Method;
    if (identifiers.TryGetValue(declaration, out var identity))
      return identity;
    // A Prompt Held in an Instance Field Belongs to the Instance That Asks It.
    var field = author.GetFields(BindingFlags.Instance | BindingFlags.Public).FirstOrDefault(field => instance is not null && ReferenceEquals(field.GetValue(instance), declaration));
    return field is not null && identifiers.TryGetValue(field, out identity) ? identity
      : throw new ArgumentException("Resolve Declaration: Supply a Member of This Template");
  }

  private static object? Invoke(MethodInfo method, Context context) => method.Invoke(context.Instance, BindingFlags.DoNotWrapExceptions, null,
    method.GetParameters().Length == 2 ? [context, context.CancellationToken] : [context], null);

  private static void ValidateHandler(MethodInfo method, System.Type result)
  {
    var parameters = method.GetParameters();
    if (method.IsStatic || method.ReturnType != result || parameters.Length is < 1 or > 2 || parameters[0].ParameterType != typeof(Context)
      || parameters.Length == 2 && parameters[1].ParameterType != typeof(CancellationToken))
      throw new ArgumentException($"Declare Template Member {method.Name}: Use an Instance Task Handler Taking Context and an Optional CancellationToken");
  }
}

/// <summary>The names a plugin stores its streams and records under, by the identifiers its classes state.</summary>
internal sealed class StoredNames(string plugin)
{
  internal Dictionary<string, string> Streams { get; } = new(StringComparer.Ordinal);
  internal Dictionary<string, string> Records { get; } = new(StringComparer.Ordinal);

  internal string Stream(string local) => Streams[local] = Member(local);
  internal string Record(string local) => Records[local] = Member(local);

  /// <summary>An identifier under this plugin; one that already is stays as written.</summary>
  private string Member(string local) => local.StartsWith($"{plugin}.", StringComparison.Ordinal) ? local : Identifiers.Build("", local, plugin);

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
