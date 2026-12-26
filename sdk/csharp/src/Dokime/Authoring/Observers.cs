/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Collections;
using System.Reflection;
using System.Runtime.CompilerServices;
using Dokime.Plugins;
using Google.Protobuf;
using Google.Protobuf.WellKnownTypes;
using Harmos.Plugins;

namespace Dokime.Templates;

/// <summary>What the observer forms share: when to sample, and which records it may write.</summary>
/// <remarks>Each sampling period opens a fresh instance, so its fields hold what one period needs.</remarks>
public abstract class Observer
{
  private protected Observer()
  {
  }
  /// <summary>The time between samples.</summary>
  public virtual TimeSpan Interval => TimeSpan.FromSeconds(1);
  /// <summary>A plugin Duration setting that replaces <see cref="Interval"/>.</summary>
  public virtual string IntervalSetting => "";
  /// <summary>A plugin Duration setting that replaces the host's window length.</summary>
  public virtual string WindowSetting => "";
  /// <summary>Ends the execution at the first failed sample, which otherwise stays a gap while sampling goes on.</summary>
  public virtual bool Strict => false;
  /// <summary>The records it writes with <c>context.RecordAsync</c>.</summary>
  public virtual IReadOnlyList<RecordType> Records => [];
  /// <summary>Releases what this instance holds, once its sampling period ends.</summary>
  public virtual Task CloseAsync() => Task.CompletedTask;

  /// <summary>Every record it writes, its own form's included.</summary>
  internal virtual IReadOnlyList<RecordType> Written => Records;
  internal virtual Task EndAsync() => CloseAsync();

  internal abstract IReadOnlyList<StreamType> Observed
  {
    get;
  }
  internal abstract void Register(Registrar registrar, IReadOnlyList<string> streams, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context);

  /// <summary>Calls <c>RegisterWire</c> with the row class as a type parameter the library's own can bind to.</summary>
  private protected void RegisterRow(System.Type owner, params object[] arguments) =>
    owner.GetMethod("RegisterWire", BindingFlags.Instance | BindingFlags.NonPublic)!.MakeGenericMethod(Observed[0].Shape.Type)
      .Invoke(this, BindingFlags.DoNotWrapExceptions, null, arguments, null);
}

/// <summary>Samples one tick at a time: one stream, as in <c>class RailObserver : Observer&lt;Rail&gt;</c>, or several read
/// together, as in <c>Observer&lt;(Rail, Heatsink)&gt;</c>.</summary>
/// <remarks>In a tuple, a <c>Rail?</c> may answer no row, and an <c>IReadOnlyList&lt;Rail&gt;</c> any number of them.</remarks>
public abstract class Observer<T> : Observer
{
  /// <summary>The streams it feeds, in the order of <typeparamref name="T"/>; override it with <c>Rail.Named(...)</c> to feed another
  /// one with the same fields.</summary>
  public virtual IReadOnlyList<StreamType> Streams => [.. Parts(typeof(T)).Select(Row)];
  public abstract Task<T> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default);

  internal override IReadOnlyList<StreamType> Observed
  {
    get
    {
      var rows = Parts(typeof(T)).Select(part => Row(part).Shape).ToArray();
      return Streams is var streams && streams.Select(stream => stream.Shape).SequenceEqual(rows) ? streams
        : throw new ArgumentException($"Declare Observer {GetType().Name}: List in Streams One of {string.Join(", ", rows.Select(row => row.Type.Name))}, in That Order");
    }
  }

  internal override void Register(Registrar registrar, IReadOnlyList<string> streams, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context)
  {
    var sampling = new Sampling<Observer<T>>(create);
    if (Observed[0].Shape.Type == typeof(T))
    {
      RegisterRow(typeof(Observer<T>), registrar, streams[0], sampling, context);
      return;
    }
    registrar.Register([.. streams.Zip(Observed, (stream, declared) => new CollectionStream(stream, declared.Shape.Descriptor, declared.Label))],
      Duration.FromTimeSpan(Interval), raw => sampling.RunAsync(async observer => Rows(await observer.SampleAsync(context(raw), raw.CancellationToken))),
      IntervalSetting, WindowSetting, onStop: _ => sampling.CloseAsync(), strict: Strict);

    IReadOnlyList<(string, IMessage)> Rows(T sampled) =>
      [.. streams.SelectMany((stream, index) => (sampled is ITuple several ? several[index] : sampled) switch
      {
        null => [],
        IMessage row => [(stream, row)],
        var rows => ((IEnumerable)rows).Cast<IMessage>().Select(row => (stream, row)),
      })];
  }

  private void RegisterWire<TRow>(Registrar registrar, string stream, Sampling<Observer<TRow>> sampling, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context)
    where TRow : IMessage<TRow>, new() =>
    registrar.Register<TRow>(stream, Duration.FromTimeSpan(Interval),
      raw => sampling.RunAsync(observer => observer.SampleAsync(context(raw), raw.CancellationToken)), Observed[0].Label,
      IntervalSetting, WindowSetting, onStop: _ => sampling.CloseAsync(), strict: Strict);

  // The Language Nests a Tuple's Eighth and Later Elements in Another Tuple.
  private static IEnumerable<System.Type> Parts(System.Type type) => type.IsAssignableTo(typeof(ITuple))
    ? type.GenericTypeArguments.SelectMany((part, index) => index == 7 ? Parts(part) : [part])
    : [type];
  private static StreamType Row(System.Type part) => part.GetInterface("IEnumerable`1")?.GenericTypeArguments[0] ?? part;
}

/// <summary>Answers a whole host window per call, one row per sample, for streams too fast to sample one at a time.</summary>
/// <remarks>Row <c>i</c> is due at <c>window.Start + i * window.Period</c>; return exactly <c>window.Count</c> rows.</remarks>
public abstract class WindowObserver<T> : Observer where T : Stream<T>
{
  /// <summary>The stream it feeds; override it with <c>Rail.Named(...)</c> to feed another one with the same fields.</summary>
  public virtual StreamType<T> Stream => (StreamType<T>)RowShape<T>.Current.Declared;
  public abstract Task<IReadOnlyList<T>> SampleAsync(Dokime.Operations.Context context, SampleWindow window, CancellationToken cancellationToken = default);

  internal override IReadOnlyList<StreamType> Observed => [Stream];
  internal override void Register(Registrar registrar, IReadOnlyList<string> streams, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) =>
    RegisterRow(typeof(WindowObserver<T>), registrar, streams[0], new Sampling<WindowObserver<T>>(create), context);

  private void RegisterWire<TRow>(Registrar registrar, string stream, Sampling<WindowObserver<TRow>> sampling,
    Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) where TRow : Stream<TRow>, IMessage<TRow>, new() =>
    registrar.Register<TRow>(stream, Duration.FromTimeSpan(Interval), (raw, window) => sampling.RunAsync(observer =>
      observer.SampleAsync(context(raw), new(window.Start.ToDateTimeOffset(), window.Period.ToTimeSpan(), window.Count), raw.CancellationToken)),
      Stream.Label, IntervalSetting, WindowSetting, onStop: _ => sampling.CloseAsync(), strict: Strict);
}

/// <summary>The samples one <see cref="WindowObserver{T}"/> call answers.</summary>
public sealed record SampleWindow(DateTimeOffset Start, TimeSpan Period, ulong Count);

/// <summary>What a template's <c>Streams</c> lists: a <see cref="Producer{T}"/>, a stream another member of the plugin feeds, the
/// identifier of a stream another plugin owns, or a stream nothing feeds, which its steps write with <c>context.SampleAsync</c>.</summary>
public abstract class StreamSource
{
  private protected StreamSource()
  {
  }
  public static implicit operator StreamSource(System.Type type) => new PluginStream(type);
  public static implicit operator StreamSource(StreamType stream) => new PluginStream(stream);
  public static implicit operator StreamSource(string identifier) => new ExternalStream(identifier);
}

internal sealed class PluginStream(StreamType stream) : StreamSource
{
  internal StreamType Stream { get; } = stream;
}

internal sealed class ExternalStream(string identifier) : StreamSource
{
  internal string Identifier { get; } = identifier;
}

/// <summary>A stream the plugin publishes whenever its device has a row, instead of at an interval.</summary>
public abstract class Producer : StreamSource
{
  private protected Producer()
  {
  }
  internal abstract StreamType Fed
  {
    get;
  }
  internal abstract void Register(Registrar registrar, string stream, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context);
}

/// <summary>Feeds <typeparamref name="T"/> from a handler, as in <c>Streams => [new Producer&lt;Rail&gt;(PublishAsync)]</c>.</summary>
public sealed class Producer<T>(Func<Dokime.Operations.Context, Publisher<T>, Task> produce, StreamType<T>? stream = null) : Producer where T : Stream<T>
{
  internal override StreamType Fed { get; } = stream ?? (StreamType<T>)RowShape<T>.Current.Declared;
  internal override void Register(Registrar registrar, string identifier, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) =>
    GetType().GetMethod(nameof(RegisterWire), BindingFlags.Instance | BindingFlags.NonPublic)!.MakeGenericMethod(typeof(T))
      .Invoke(this, BindingFlags.DoNotWrapExceptions, null, [registrar, identifier, context], null);

  private void RegisterWire<TRow>(Registrar registrar, string identifier, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context)
    where TRow : T, IMessage<TRow>, new() =>
    registrar.Register<TRow>(identifier, (raw, publisher) => produce(context(raw), new Publisher<T>((row, at) =>
      publisher.PublishAsync((TRow)row, at is null ? null : Timestamp.FromDateTimeOffset(at.Value)))), Fed.Label);
}

public sealed class Publisher<T>
{
  private readonly Func<T, DateTimeOffset?, ValueTask> publish;
  internal Publisher(Func<T, DateTimeOffset?, ValueTask> publish) => this.publish = publish;
  public ValueTask PublishAsync(T row, DateTimeOffset? at = null) => publish(row, at);
}

/// <summary>The one observer instance of a sampling period, shared by every execution that samples in it.</summary>
internal sealed class Sampling<TObserver>(Func<Observer> create) where TObserver : Observer
{
  private readonly SemaphoreSlim gate = new(1);
  private TObserver? current;

  internal async Task<TResult> RunAsync<TResult>(Func<TObserver, Task<TResult>> sample)
  {
    await gate.WaitAsync();
    try
    {
      return await sample(current ??= (TObserver)create());
    }
    finally
    {
      gate.Release();
    }
  }

  internal async Task CloseAsync()
  {
    await gate.WaitAsync();
    try
    {
      var closing = current;
      current = null;
      if (closing is not null)
        await closing.EndAsync();
    }
    finally
    {
      gate.Release();
    }
  }
}
