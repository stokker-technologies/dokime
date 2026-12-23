// SPDX-License-Identifier: Apache-2.0

using System.Collections.Concurrent;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Harmos.Plugins;
using Harmos;
using Dokime.Templates;

namespace Dokime.Plugins;

/// <summary>Composed suites served through the exact-revision Harmos SDK.</summary>
internal sealed partial class Plugin(Dokime.Plugin author, string identifier, string version, params SuiteBinding[] suites)
{
  private readonly Harmos.Plugins.Plugin transport = new(identifier, version);
  private readonly ConcurrentDictionary<string, Lazy<Task<ExecutionResource>>> resources = new();
  private readonly RecordContracts records = new();
  private readonly Dictionary<string, RecordType> stored = new(StringComparer.Ordinal);
  private readonly StreamContracts streams = new();
  private readonly Dictionary<string, System.Type?> fed = new(StringComparer.Ordinal);
  internal StoredNames Names { get; } = new(identifier);
  private readonly SecretsDeclarations secrets = new();
  private readonly PromptDefinitions prompts = new();
  private bool built;
  private readonly Dictionary<System.Type, Dokime.Operations.Settings> settings = new();
  private Dictionary<System.Type, Dokime.Operations.Settings> snapshots = new();
  private readonly object activationGate = new();
  private readonly Dictionary<System.Type, Lazy<Task<Dokime.Operations.Resource>>> activationResources = new();
  private bool resourcesClosed;

  internal async Task<T> Resource<T>(Dokime.Operations.Context context) where T : Dokime.Operations.Resource, new()
  {
    Lazy<Task<Dokime.Operations.Resource>> pending;
    lock (activationGate)
    {
      if (resourcesClosed || !author.Resources.Contains(typeof(T)))
        throw new ArgumentException("Open Resource: Declare the Resource Class and Activate the Plugin");
      if (!activationResources.TryGetValue(typeof(T), out pending!))
      {
        pending = new Lazy<Task<Dokime.Operations.Resource>>(async () =>
        {
          var value = new T();
          await value.OpenAsync(context);
          return value;
        });
        activationResources.Add(typeof(T), pending);
      }
    }
    try
    {
      return (T)await pending.Value;
    }
    catch
    {
      lock (activationGate)
      {
        if (activationResources.GetValueOrDefault(typeof(T)) == pending)
          activationResources.Remove(typeof(T));
      }
      throw;
    }
  }

  private async Task CloseActivationResourcesAsync()
  {
    Lazy<Task<Dokime.Operations.Resource>>[] pending;
    lock (activationGate)
    {
      resourcesClosed = true;
      pending = activationResources.Values.Reverse().ToArray();
      activationResources.Clear();
    }
    var failures = new List<Exception>();
    foreach (var resource in pending)
    {
      try
      {
        var value = await resource.Value;
        await value.CloseAsync();
      }
      catch (Exception error)
      {
        failures.Add(error);
      }
    }
    if (failures.Count > 0)
      throw new AggregateException("Close Plugin Resources: Resolve the Release Failures, Then Restart", failures);
  }
  public IReadOnlyList<SuiteBinding> Suites { get; } = Check(suites);

  private static SuiteBinding[] Check(SuiteBinding[] suites)
  {
    var identifiers = new HashSet<string>(StringComparer.Ordinal);
    foreach (var suite in suites)
    {
      Unique(identifiers, suite.Metadata.Identifier);
      foreach (var template in suite.Templates)
        Unique(identifiers, template.Definition.Metadata.Identifier);
    }
    return suites;
  }

  internal void Lane(Dokime.Lane lane) => transport.Lane(lane.Native);

  public Plugin Setting(System.Type type)
  {
    if (built || !typeof(Dokime.Operations.Settings).IsAssignableFrom(type) || settings.ContainsKey(type))
      throw new ArgumentException("Declare Settings: List Each Settings Class Once Before Building the Plugin");
    var value = (Dokime.Operations.Settings)(Activator.CreateInstance(type)
      ?? throw new ArgumentException("Declare Settings: Supply a Public Default Constructor"));
    settings.Add(type, value);
    // Each Declaration Joins the Library Settings Section, Not a Section of Its Own.
    transport.Register(registrar =>
    {
      foreach (var declaration in value.Declarations.Select(setting => setting.ToWire()))
        registrar.Register(declaration.Name, declaration.Default, declaration.Title, declaration.Description, declaration.Minimum,
          declaration.Maximum, declaration.Choices, declaration.Required);
    });
    return this;
  }

  public T Settings<T>() where T : Dokime.Operations.Settings =>
    snapshots.TryGetValue(typeof(T), out var value) ? (T)value
      : throw new ArgumentException("Read Settings: Declare the Settings Class on the Plugin");

  public Plugin Secret(Dokime.Operations.Secret secret)
  {
    if (built)
      throw new InvalidOperationException("Declare Secret: Plugin Is Already Built");
    ArgumentException.ThrowIfNullOrWhiteSpace(secret.Identifier);
    if (secrets.Secrets.Any(item => item.Metadata.Identifier == secret.Identifier))
      throw new ArgumentException($"Declare Secret {secret.Label}: State Another Identifier; {secret.Identifier} Is Already Used");
    secrets.Secrets.Add(new SecretDeclaration
    {
      Metadata = new Metadata { Identifier = secret.Identifier, Label = secret.Label },
      Required = secret.Required
    });
    return this;
  }

  public Plugin Operation<TRequest, TResponse>(Dokime.Operations.Operation<TRequest, TResponse> operation,
      Func<Dokime.Operations.Context, TRequest, Task<TResponse>> handler)
  {
    if (built)
      throw new InvalidOperationException("Declare Operation: Create the Plugin Before Serving It");
    transport.Register(registrar => operation.Register(registrar, raw => new Dokime.Operations.Context(author, raw), handler));
    return this;
  }

  public Plugin Requires<TRequest, TResponse>(Operation<TRequest, TResponse> operation)
      where TRequest : IMessage<TRequest>, new() where TResponse : IMessage<TResponse>, new()
  {
    transport.Register(registrar => registrar.Register(operation));
    return this;
  }

  /// <summary>Add instrument operations or requirements before serving.</summary>
  internal Harmos.Plugins.Plugin Build()
  {
    if (built)
      return transport;
    if (author.Failure is { } failure)
      transport.FailureMapper(failure);
    transport.Register(Register);
    built = true;
    return transport;
  }

  private void Register(Registrar registrar)
  {
    var label = author.Label;
    if (string.IsNullOrWhiteSpace(label))
      throw new ArgumentException($"Declare Plugin {identifier}: Give It a Label");
    var metadata = new Metadata { Identifier = identifier, Label = label, Description = author.Description };
    metadata.Tags.Add(author.Tags);
    foreach (var (name, value) in author.Attributes)
      metadata.Attributes.Add(name, Scalars.Encode(value));
    registrar.Register(metadata);
    foreach (var type in author.GetType().Assembly.GetTypes())
      foreach (var field in type.GetFields(System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.Public | System.Reflection.BindingFlags.NonPublic))
        if (typeof(Dokime.Operations.IOperationReference).IsAssignableFrom(field.FieldType)
          && field.GetValue(null) is Dokime.Operations.IOperationReference reference)
          reference.Declare(registrar);
    foreach (var operation in System.Enum.GetValues<HostOperation>())
      this.Requires(operation);
    // Name Every Stream and Record First, So Any Document May Read What Another Template Declares.
    foreach (var template in Suites.SelectMany(suite => suite.Templates))
      Register(registrar, template);
    foreach (var listed in Suites.SelectMany(suite => suite.Templates).SelectMany(template => template.Streams).OfType<PluginStream>())
      if (!fed.ContainsKey(Names.Stream(listed.Stream.Identifier)))
        Write(registrar, listed.Stream);
    var section = new Suites();
    foreach (var suite in Suites)
    {
      var definition = new Dokime.SuiteDefinition { Metadata = suite.Metadata.Clone() };
      foreach (var template in suite.Templates)
      {
        Register(registrar, template, definition);
      }
      section.Suites_.Add(definition);
    }
    if (Suites.Count > 0)
    {
      Inputs.Register(registrar, identifier, section);
      registrar.Register(section);
    }
    if (streams.Streams.Count > 0)
      registrar.Register(streams);
    if (records.Records.Count > 0)
      registrar.Register(records);
    if (prompts.Prompts.Count > 0)
      registrar.Register(prompts);
    if (secrets.Secrets.Count > 0)
      registrar.Register(secrets);
    var read = author.TraceabilityAsync;
    if (read.Method.DeclaringType != typeof(Dokime.Plugin))
    {
      var contribution = new TraceabilityContribution { Read = $"{identifier}.traceability.read" };
      registrar.Register(new Operation<TraceabilityReadRequest, TraceabilityReadResponse>(contribution.Read, Visibility.Protected), async (raw, request) =>
      {
        var entries = await read(new Dokime.Operations.Context(author, raw), raw.CancellationToken);
        return new TraceabilityReadResponse { Entries = { entries.Select(entry => entry.ToWire()) } };
      });
      registrar.Register(contribution);
    }
    registrar.Register(new Operation<Empty, Empty>($"{identifier}.initialize", Visibility.Protected), async (raw, request) =>
    {
      resourcesClosed = false;
      if (settings.Count > 0)
      {
        var snapshot = await new Harmos.Plugins.HostRoot(raw).Plugins.Settings.List(cancellationToken: raw.CancellationToken);
        var loaded = new Dictionary<System.Type, Dokime.Operations.Settings>();
        foreach (var type in settings.Keys)
        {
          var value = (Dokime.Operations.Settings)Activator.CreateInstance(type)!;
          value.Load(snapshot.Value);
          loaded.Add(type, value);
        }
        snapshots = loaded;
      }
      try
      {
        await author.InitializeAsync(new Dokime.Operations.Context(author, raw), raw.CancellationToken);
      }
      catch
      {
        await CloseActivationResourcesAsync();
        snapshots.Clear();
        throw;
      }
      return new Empty();
    });
    registrar.Register(new Operation<Empty, Empty>($"{identifier}.finalize", Visibility.Protected), async (raw, request) =>
    {
      try
      {
        await author.FinalizeAsync(new Dokime.Operations.Context(author, raw), raw.CancellationToken);
        return new Empty();
      }
      finally
      {
        try
        {
          await CloseActivationResourcesAsync();
        }
        finally
        {
          snapshots.Clear();
          await DisposeResourcesAsync();
        }
      }
    });
  }

  /// <summary>Register what a template captures and writes, once each however many templates list it.</summary>
  private void Register(Registrar registrar, Template template)
  {
    foreach (var (index, observer) in template.Observers.Index())
    {
      var stream = observer.Observed;
      if (fed.GetValueOrDefault(Names.Stream(stream.Identifier)) != observer.GetType())
      {
        var identity = Feed(stream, observer.GetType());
        observer.Register(registrar, identity, () => template.Create().Observers[index], Operations);
      }
      foreach (var record in observer.Records)
        Store(registrar, record);
    }
    foreach (var producer in template.Streams.OfType<Producer>())
      producer.Register(registrar, Feed(producer.Fed, null), Operations);
    foreach (var record in template.Records)
      Store(registrar, record);

    Dokime.Operations.Context Operations(Harmos.Plugins.Context raw) => new(author, raw);
  }

  private string Feed(StreamType stream, System.Type? observer)
  {
    if (string.IsNullOrWhiteSpace(stream.Label))
      throw new ArgumentException($"Declare Stream {stream.Identifier}: Give It a Label");
    var identity = Names.Stream(stream.Identifier);
    if (!fed.TryAdd(identity, observer))
      throw new ArgumentException($"Declare Observer of {stream.Identifier}: Feed Each Stream From One Observer");
    streams.Streams.Add(new StreamContract { Identifier = identity, Fields = { stream.Shape.Fields } });
    return identity;
  }

  /// <summary>Declare a stream no observer or producer feeds, which the steps of the templates listing it write.</summary>
  private void Write(Registrar registrar, StreamType stream)
  {
    var identity = Names.Stream(stream.Identifier);
    var row = stream.Shape.Descriptor;
    if (streams.Streams.FirstOrDefault(known => known.Identifier == identity) is { } known)
    {
      if (known.Row != row.FullName)
        throw new ArgumentException($"Declare Stream {identity}: Share One Row Class Across Templates");
      return;
    }
    if (string.IsNullOrWhiteSpace(stream.Label))
      throw new ArgumentException($"Declare Stream {stream.Identifier}: Give It a Label");
    if (row.Fields.InFieldNumberOrder().FirstOrDefault(field => field.IsRepeated) is { } list)
      throw new ArgumentException($"Declare Stream {stream.Identifier}: Give {list.Name} One Value per Row, Not a List");
    stream.Shape.Register(registrar);
    streams.Streams.Add(new StreamContract { Identifier = identity, Label = stream.Label, Row = row.FullName, Fields = { stream.Shape.Fields } });
  }

  private void Store(Registrar registrar, RecordType record)
  {
    var identity = Names.Record(record.Identifier);
    if (stored.TryGetValue(identity, out var known))
    {
      if (known.Shape != record.Shape || known.Label != record.Label)
        throw new ArgumentException($"Declare Record \"{record.Label}\" ({record.Shape.Type.Name}): \"{known.Label}\" ({known.Shape.Type.Name}) "
          + $"Already Uses {identity}; State Another Identifier");
      return;
    }
    stored.Add(identity, record);
    record.Shape.Register(registrar);
    records.Records.Add(new RecordContract
    {
      Metadata = new Metadata { Identifier = identity, Label = record.Label },
      Message = record.Shape.Descriptor.FullName,
      Fields = { record.Shape.Fields }
    });
  }

  private void Register(Registrar registrar, Template template, Dokime.SuiteDefinition suite)
  {
    var name = template.Definition.Metadata.Identifier;
    var definition = template.Definition;
    definition.ExecutionDocument = template.ExecutionDocument is { } execution ? Names.Qualify(execution.ToMessage()) : null;
    definition.CycleDocument = template.CycleDocument is { } cycle ? Names.Qualify(cycle.ToMessage()) : null;
    definition.Materialize = Identifiers.Build("", "materialize", name);
    // Cleanup Always Exists to Release SDK-Owned Resources.
    definition.Cleanup = Identifiers.Build("", "cleanup", name);
    definition.Initialize = Identifiers.Build("", "initialize", name);
    suite.Templates.Add(definition);

    foreach (var step in template.Steps)
    {
      var operation = step.Identifier;
      // Declare the Procedure on the Template So Catalogs Show It Before Materialization.
      definition.Steps.Add(new Dokime.Step { Metadata = new Metadata { Identifier = operation, Label = step.Label }, Operation = operation, Repeatable = step.Repeatable });
      registrar.Register(new Operation<StepsExecuteRequest, StepsExecuteResponse>(operation, Visibility.Protected, policy: step.Policy, replaySafe: step.ReplaySafe), async (raw, request) =>
      {
        Validate(raw, request.Execution, name, request.TestCase, request.Origin, operation);
        if (!request.TestCase.Steps.Any(item => item.Metadata.Identifier == request.Step && item.Operation == operation))
          throw new ArgumentException($"{operation}: Step Does Not Match the Frozen Case");
        var context = await GetContextAsync(raw, template, request.TestCase);
        await (Task)context.Case.Steps[request.Step](context)!;
        return new StepsExecuteResponse();
      });
    }
    foreach (var criterion in template.Criteria)
    {
      var operation = criterion.Identifier;
      registrar.Register(new Operation<CriteriaEvaluateRequest, CriteriaEvaluateResponse>(operation, Visibility.Protected, policy: criterion.Policy, replaySafe: criterion.ReplaySafe), async (raw, request) =>
      {
        Validate(raw, request.Execution, name, request.TestCase, request.Origin, operation);
        if (!request.TestCase.Criteria.Any(item => item.Metadata.Identifier == request.Criterion && item.Operation == operation))
          throw new ArgumentException($"{operation}: Criterion Does Not Match the Frozen Case");
        var context = await GetContextAsync(raw, template, request.TestCase);
        var answered = (Task)context.Case.Criteria[request.Criterion](context)!;
        await answered;
        // The Template Declared Which Answers Its Task Holds: a bool, a Check or Several.
        return answered.GetType().GetProperty(nameof(Task<bool>.Result))!.GetValue(answered) switch
        {
          bool passed => new CriteriaEvaluateResponse { Passed = passed },
          Check check => new CriteriaEvaluateResponse { Checks = new CriterionChecks { Checks = { check.ToWire() } } },
          IEnumerable<Check> checks => new CriteriaEvaluateResponse { Checks = new CriterionChecks { Checks = { checks.Select(check => check.ToWire()) } } },
          _ => throw new ArgumentException($"{operation}: Return a bool, a Check or a List of Checks")
        };
      });
    }
    foreach (var prompt in template.Prompts)
    {
      var identity = template.Resolve(prompt);
      var value = prompt.Definition.Clone();
      value.Metadata ??= new Metadata();
      value.Metadata.Identifier = identity;
      value.OwnerSuite = template.OwnerSuite;
      value.Template = name;
      prompts.Prompts.Add(value);
    }
    registrar.Register(new Operation<TestCasesMaterializeRequest, TestCasesMaterializeResponse>(definition.Materialize, Visibility.Protected), (raw, request) =>
    {
      try
      {
        raw.Scope();
        throw new ArgumentException($"{definition.Materialize}: Materialization Requires No Execution Scope");
      }
      catch (OperationException error) when (error.Failure.Code == "scope_required") { }
      if (request.Template != name)
        throw new ArgumentException($"{definition.Materialize}: Materialization Requires the Named Template and No Execution Scope");
      return Task.FromResult(new TestCasesMaterializeResponse { TestCase = template.Bind(request.Parameters, Names).Message });
    });
    registrar.Register(new Operation<ExecutionsInitializeRequest, ExecutionsInitializeResponse>(definition.Initialize, Visibility.Protected), async (raw, request) =>
      {
        Validate(raw, request.Execution, name, request.TestCase, request.Origin, definition.Initialize);
        var context = await GetContextAsync(raw, template, request.TestCase);
        await context.Instance.InitializeAsync(context, context.CancellationToken);
        return new ExecutionsInitializeResponse();
      });
    registrar.Register(new Operation<ExecutionsCleanupRequest, ExecutionsCleanupResponse>(definition.Cleanup, Visibility.Protected), async (raw, request) =>
    {
      Validate(raw, request.Execution, name, request.TestCase, request.Origin, definition.Cleanup);
      var key = $"{name}/{raw.Scope()}";
      resources.TryGetValue(key, out var pending);
      ExecutionResource? owned = null;
      try
      {
        owned = pending is null ? null : await pending.Value;
        var context = owned is null ? await PrepareAsync() : new Dokime.Templates.Context(author, raw, template, owned.Case, owned.Instance, request.Termination);
        await context.Instance.CleanupAsync(context, context.CancellationToken);
      }
      finally
      {
        if (resources.TryRemove(key, out _) && owned?.Instance is IAsyncDisposable resource)
          await resource.DisposeAsync();
      }
      return new ExecutionsCleanupResponse();

      // Nothing Ran Before This Cleanup, So It Opens an Instance of Its Own.
      async Task<Dokime.Templates.Context> PrepareAsync()
      {
        var opened = await OpenAsync(raw, template, request.TestCase);
        return new(author, raw, template, opened.Case, opened.Instance, request.Termination);
      }
    });
  }

  private async Task<Dokime.Templates.Context> GetContextAsync(Harmos.Plugins.Context raw, Template template, TestCase testCase)
  {
    var key = $"{template.Definition.Metadata.Identifier}/{raw.Scope()}";
    var pending = resources.GetOrAdd(key, _ => new Lazy<Task<ExecutionResource>>(() => OpenAsync(raw, template, testCase)));
    var owned = await pending.Value;
    if (!owned.Case.Message.Equals(testCase))
      throw new ArgumentException("Read Execution Resource: Frozen Case Changed Within the Same Scope");
    return new Dokime.Templates.Context(author, raw, template, owned.Case, owned.Instance);
  }

  private async Task<ExecutionResource> OpenAsync(Harmos.Plugins.Context raw, Template template, TestCase testCase)
  {
    var bound = template.Rebind(testCase, Names);
    await Inputs.PrepareAsync(raw, testCase);
    var instance = template.Create();
    instance.Load(testCase, execution: true);
    return new ExecutionResource(bound, instance);
  }

  private void Validate(Harmos.Plugins.Context raw, string execution, string template, TestCase testCase, Origin origin, string action)
  {
    if (string.IsNullOrWhiteSpace(execution) || raw.Scope() != execution || testCase is null ||
        origin?.PluginRun is not { } run || string.IsNullOrWhiteSpace(run.Plugin) || run.Template != template || !testCase.Equals(run.TestCase))
      throw new ArgumentException($"{action}: Execution Scope, Origin and Frozen Case Must Agree");
  }

  private async Task DisposeResourcesAsync()
  {
    List<Exception> failures = [];
    foreach (var key in resources.Keys)
    {
      if (!resources.TryRemove(key, out var pending))
        continue;
      try
      {
        var owned = await pending.Value;
        if (owned.Instance is IAsyncDisposable resource)
          await resource.DisposeAsync();
      }
      catch (Exception failure)
      {
        failures.Add(failure);
      }
    }
    if (failures.Count > 0)
      throw new AggregateException("Dispose Execution Resources: Cleanup Failed", failures);
  }

  private static void Unique(HashSet<string> identifiers, string identifier)
  {
    ArgumentException.ThrowIfNullOrWhiteSpace(identifier);
    if (!identifiers.Add(identifier))
      throw new ArgumentException($"Build Plugin: Duplicate Identifier {identifier}");
  }
  private sealed record ExecutionResource(BoundCase Case, TestTemplate Instance);
}
