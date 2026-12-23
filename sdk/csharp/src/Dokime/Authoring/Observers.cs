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
using Dokime.Plugins;
using Google.Protobuf;
using Google.Protobuf.Reflection;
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
  /// <summary>The records it writes with <c>context.RecordAsync</c>.</summary>
  public virtual IReadOnlyList<RecordType> Records => [];
  /// <summary>Releases what this instance holds, once its sampling period ends.</summary>
  public virtual Task CloseAsync() => Task.CompletedTask;

  internal abstract StreamType Observed
  {
    get;
  }
  internal abstract void Register(Registrar registrar, string stream, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context);
}

/// <summary>Samples one row at a time, as in <c>class RailObserver : Observer&lt;Rail&gt;</c>.</summary>
public abstract class Observer<T> : Observer where T : Stream<T>
{
  /// <summary>The stream it feeds; override it with <c>Rail.Named(...)</c> to feed another one with the same fields.</summary>
  public virtual StreamType<T> Stream => (StreamType<T>)RowShape<T>.Current.Declared;
  public abstract Task<T> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default);

  internal override StreamType Observed => Stream;
  internal override void Register(Registrar registrar, string stream, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) =>
    Sampling<Observer<T>>.Register(typeof(Observer<T>), nameof(RegisterWire), registrar, stream, this, create, context);

  private static void RegisterWire<TRow>(Registrar registrar, string stream, Observer declared, Sampling<Observer<T>> sampling,
    Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) where TRow : T, IMessage<TRow>, new() =>
    registrar.Register<TRow>(stream, Duration.FromTimeSpan(declared.Interval),
      raw => sampling.RunAsync(async observer => (TRow)await observer.SampleAsync(context(raw), raw.CancellationToken)), declared.Observed.Label,
      declared.IntervalSetting, declared.WindowSetting, onStop: _ => sampling.CloseAsync());
}

/// <summary>Answers a whole host window per call, one row per sample, for streams too fast to sample one at a time.</summary>
/// <remarks>Row <c>i</c> is due at <c>window.Start + i * window.Period</c>; return exactly <c>window.Count</c> rows.</remarks>
public abstract class WindowObserver<T> : Observer where T : Stream<T>
{
  /// <summary>The stream it feeds; override it with <c>Rail.Named(...)</c> to feed another one with the same fields.</summary>
  public virtual StreamType<T> Stream => (StreamType<T>)RowShape<T>.Current.Declared;
  public abstract Task<IReadOnlyList<T>> SampleAsync(Dokime.Operations.Context context, SampleWindow window, CancellationToken cancellationToken = default);

  internal override StreamType Observed => Stream;
  internal override void Register(Registrar registrar, string stream, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) =>
    Sampling<WindowObserver<T>>.Register(typeof(WindowObserver<T>), nameof(RegisterWire), registrar, stream, this, create, context);

  private static void RegisterWire<TRow>(Registrar registrar, string stream, Observer declared, Sampling<WindowObserver<T>> sampling,
    Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) where TRow : T, IMessage<TRow>, new() =>
    registrar.Register<TRow, WindowColumns<T>>(stream, Duration.FromTimeSpan(declared.Interval), (raw, window) => sampling.RunAsync(async observer =>
    {
      var selected = new SampleWindow(window.Start.ToDateTimeOffset(), window.Period.ToTimeSpan(), window.Count);
      return new WindowColumns<T>(await observer.SampleAsync(context(raw), selected, raw.CancellationToken));
    }), declared.Observed.Label, declared.IntervalSetting, declared.WindowSetting, onStop: _ => sampling.CloseAsync());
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

  internal static void Register(System.Type owner, string method, Registrar registrar, string stream, TObserver declared, Func<Observer> create,
    Func<Harmos.Plugins.Context, Dokime.Operations.Context> context) =>
    owner.GetMethod(method, BindingFlags.Static | BindingFlags.NonPublic)!.MakeGenericMethod(declared.Observed.Shape.Type)
      .Invoke(null, BindingFlags.DoNotWrapExceptions, null, [registrar, stream, declared, new Sampling<TObserver>(create), context], null);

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
        await closing.CloseAsync();
    }
    finally
    {
      gate.Release();
    }
  }
}

/// <summary>A window's rows as the columns message the library asks for; it goes once the library takes rows.</summary>
internal sealed class WindowColumns<T> : IMessage<WindowColumns<T>> where T : Stream<T>
{
  private static readonly MessageDescriptor Columns = Describe();
  private readonly IReadOnlyList<T> rows;
  private int next;

  public WindowColumns() : this([])
  {
  }
  internal WindowColumns(IReadOnlyList<T> rows) => this.rows = rows;

  /// <summary>The next field's values: the library reads every column once, in field order.</summary>
  public IList Next => RowShape<T>.Current.Slots[next++].Column(rows);

  MessageDescriptor IMessage.Descriptor => Columns;
  void IMessage.MergeFrom(CodedInputStream input) => throw new NotSupportedException();
  void IMessage<WindowColumns<T>>.MergeFrom(WindowColumns<T> other) => throw new NotSupportedException();
  void IMessage.WriteTo(CodedOutputStream output) => throw new NotSupportedException();
  int IMessage.CalculateSize() => throw new NotSupportedException();
  WindowColumns<T> IDeepCloneable<WindowColumns<T>>.Clone() => throw new NotSupportedException();
  public bool Equals(WindowColumns<T>? other) => ReferenceEquals(this, other);

  private static MessageDescriptor Describe()
  {
    var row = RowShape<T>.Current.Descriptor;
    var message = row.ToProto();
    message.Name += "Columns";
    message.OneofDecl.Clear();
    foreach (var field in message.Field)
    {
      field.Label = FieldDescriptorProto.Types.Label.Repeated;
      field.ClearOneofIndex();
      field.ClearProto3Optional();
    }
    var file = new FileDescriptorProto { Name = $"{row.File.Package.Replace('.', '/')}/{message.Name}.proto", Package = row.File.Package, Syntax = "proto3", MessageType = { message } };
    var names = Enumerable.Repeat(nameof(Next), message.Field.Count).ToArray();
    var generated = new GeneratedClrTypeInfo(typeof(WindowColumns<T>), new MessageParser<WindowColumns<T>>(() => new()), names, null, null, null, null);
    return FileDescriptor.FromGeneratedCode(file.ToByteArray(), [], new GeneratedClrTypeInfo(null, null, [generated])).MessageTypes[0];
  }
}
