/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Reflection;
using Google.Protobuf;
using System.Text.Json.Nodes;
using Dokime.Plugins;
using Dokime.Templates;
using Google.Protobuf.WellKnownTypes;

namespace Dokime.Operations;

/// <summary>Serves a method under the plugin's identifier, which <paramref name="identifier"/> may leave out.</summary>
[AttributeUsage(AttributeTargets.Method)]
public sealed class OperationAttribute(string identifier) : PolicyAttribute
{
  public string Identifier { get; } = identifier;
  public Visibility Visibility { get; set; } = Visibility.Public;
  /// <summary>The name of a lane listed in the plugin's lanes; empty runs the operation outside any lane.</summary>
  public string Lane { get; set; } = "";
}

/// <summary>A credential the operator stores on the host, read with <c>context.SecretAsync</c>.</summary>
public sealed record Secret(string Label, string Identifier, bool Required = true);

public sealed record TraceabilityEntry
{
  public required string Identifier
  {
    get; init;
  }
  public required object Value
  {
    get; init;
  }
  public string Label { get; init; } = "";
  public string Unit { get; init; } = "";
  public string Section { get; init; } = "";

  internal Dokime.TraceabilityEntry ToWire() => new()
  {
    Metadata = new Metadata { Identifier = Identifier, Label = Label },
    Value = Scalars.Encode(Value),
    Unit = Unit,
    Section = Section
  };
}

public class Context
{
  internal Context(Dokime.Plugin plugin, Harmos.Plugins.Context transport)
  {
    Plugin = plugin;
    Transport = transport;
    Carrier = new Plugins.Context(transport);
  }

  public Dokime.Plugin Plugin
  {
    get;
  }
  public uint Attempt => Transport.Attempt;
  internal Harmos.Plugins.Context Transport
  {
    get;
  }
  internal Plugins.Context Carrier
  {
    get;
  }
  internal HostRoot Host => Carrier.Host;
  public CancellationToken CancellationToken => Transport.CancellationToken;
  public Task<string> CancelledAsync(CancellationToken cancellationToken = default) => Transport.CancelledAsync().WaitAsync(cancellationToken);
  public async Task<DateTimeOffset> NowAsync(CancellationToken cancellationToken = default) =>
    (await new Harmos.Plugins.HostRoot(Transport).Time.Get(cancellationToken: cancellationToken)).ToDateTimeOffset();
  public async Task SleepAsync(TimeSpan duration, CancellationToken cancellationToken = default)
  {
    await new Harmos.Plugins.HostRoot(Transport).Time.Sleep(Duration.FromTimeSpan(duration), cancellationToken: cancellationToken);
  }
  public async Task<byte[]> SecretAsync(Secret secret, CancellationToken cancellationToken = default)
  {
    if (!Plugin.Secrets.Contains(secret))
      throw new ArgumentException($"Read Secret {secret.Label}: List It in the Plugin's Secrets");
    var reply = await Host.Secrets.Get(secret.Identifier, cancellationToken: cancellationToken);
    return reply.Secret.ToByteArray();
  }

  /// <summary>Writes a record a template or observer lists, as in <c>context.RecordAsync(new LoadPoint { Load = 1.0 })</c>.</summary>
  /// <remarks>Outside an execution it reaches every execution capturing at that time. <paramref name="record"/> names one returned by
  /// <c>LoadPoint.Named(...)</c>, and <paramref name="sourceAt"/> replaces the host's current time.</remarks>
  public async Task<ulong> RecordAsync<T>(T value, RecordType<T>? record = null, DateTimeOffset? sourceAt = null, OperationPolicy? policy = null,
    CancellationToken cancellationToken = default) where T : Record<T>
  {
    var identity = Stored(record);
    var at = sourceAt is null ? await new Harmos.Plugins.HostRoot(Transport).Time.Get(policy?.ToWire(), cancellationToken) : Timestamp.FromDateTimeOffset(sourceAt.Value);
    var reply = await Host.Evidence.Records.Append(Scope, identity, value.ToByteString(), at, Client.Identity(null), policy?.ToWire(), cancellationToken);
    return reply.Ordinal;
  }

  /// <summary>The execution this call belongs to; empty in operations and observers.</summary>
  private protected virtual string Scope => "";
  private protected string Stored<T>(RecordType<T>? record) where T : Record<T>
  {
    RecordType named = record is null ? typeof(T) : record;
    return Plugin.Adapter.Names.Records.GetValueOrDefault(named.Identifier)
      ?? throw new ArgumentException($"Find Record {named.Label}: List It in the Records of a Template or Observer");
  }
  public Task<T> Resource<T>() where T : Resource, new() => Plugin.Adapter.Resource<T>(this);
  public T Settings<T>() where T : Settings => Plugin.Adapter.Settings<T>();
  public BoundOperation<TRequest, TResponse> Operation<TRequest, TResponse>(Operation<TRequest, TResponse> operation) => new(this, operation);
  public Task<JsonNode?> Operation(string identifier, object? payload = null, OperationPolicy? policy = null, CancellationToken cancellationToken = default) =>
    Transport.Operation(identifier, payload, policy?.ToWire(), cancellationToken);
  public Task<StreamSubscription<T>> SubscribeAsync<T>(StreamType<T>? stream = null, CancellationToken cancellationToken = default) where T : Stream<T>
    =>
    throw new InvalidOperationException("Subscribe to Samples: Upgrade the Library to Provide Scoped Sample Demand, Cancellation and Subscription Close");
  internal Task<TResponse> CallAsync<TRequest, TResponse>(Harmos.Plugins.Operation<TRequest, TResponse> operation, TRequest request)
    where TRequest : Google.Protobuf.IMessage<TRequest>, new() where TResponse : Google.Protobuf.IMessage<TResponse>, new() => Transport.Operation(operation, request);
}

public interface StreamSubscription<T> : IAsyncEnumerable<SampleRow<T>>, IAsyncDisposable;

public sealed class BoundOperation<TRequest, TResponse>
{
  private readonly Context? context;
  private readonly Dokime.Client? client;
  private readonly Operation<TRequest, TResponse> operation;
  internal BoundOperation(Context context, Operation<TRequest, TResponse> operation)
  {
    this.context = context;
    this.operation = operation;
  }
  internal BoundOperation(Dokime.Client client, Operation<TRequest, TResponse> operation)
  {
    this.client = client;
    this.operation = operation;
  }
  public Task<TResponse> CallAsync(TRequest request, OperationPolicy? policy = null, CancellationToken cancellationToken = default)
  {
    if (client is null)
      return operation.CallAsync(context!, request, policy, cancellationToken);
    if (policy is not null)
      throw new InvalidOperationException("Call Client Operation: Publish the Host Invocation Policy Override Contract and Regenerate Bindings");
    return operation.CallAsync(client, request, cancellationToken);
  }
}

internal static class OperationRegistration
{
  internal static void Register(Plugins.Plugin plugin, Delegate handler, IReadOnlyList<Lane> lanes)
  {
    var method = handler.Method;
    var attribute = method.GetCustomAttribute<OperationAttribute>();
    var parameters = method.GetParameters();
    var valid = method.IsStatic && attribute is not null && parameters.Length is 2 or 3 && parameters[0].ParameterType == typeof(Context)
      && method.ReturnType.IsGenericType && method.ReturnType.GetGenericTypeDefinition() == typeof(Task<>);
    if (!valid || parameters.Length == 3 && parameters[2].ParameterType != typeof(CancellationToken))
      throw new ArgumentException("Declare Operation: List an Annotated Static Task<T> Handler Taking Context, Request and Optional CancellationToken");
    var lane = attribute!.Lane.Length == 0 ? null : lanes.FirstOrDefault(item => item.Name == attribute.Lane)
      ?? throw new ArgumentException($"Declare Operation {attribute.Identifier}: List Lane {attribute.Lane} on the Plugin");
    typeof(OperationRegistration).GetMethod(nameof(RegisterTyped), BindingFlags.Static | BindingFlags.NonPublic)!
      .MakeGenericMethod(parameters[1].ParameterType, method.ReturnType.GenericTypeArguments[0]).Invoke(null, [plugin, handler, attribute, lane]);
  }

  private static void RegisterTyped<TRequest, TResponse>(Plugins.Plugin plugin, Delegate handler, OperationAttribute attribute, Lane? lane)
  {
    var operation = new Operation<TRequest, TResponse>(plugin.Names.Member(attribute.Identifier), attribute.Visibility, attribute.Resolve(handler.Method.DeclaringType!), attribute.ReplaySafe, lane);
    if (handler.Method.GetParameters().Length == 3)
    {
      var body = handler.Method.CreateDelegate<Func<Context, TRequest, CancellationToken, Task<TResponse>>>();
      plugin.Operation(operation, (context, request) => body(context, request, context.CancellationToken));
      return;
    }
    var unary = handler.Method.CreateDelegate<Func<Context, TRequest, Task<TResponse>>>();
    plugin.Operation(operation, unary);
  }
}
