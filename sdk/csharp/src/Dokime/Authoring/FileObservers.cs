/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Collections.Concurrent;
using System.Reflection;
using System.Text;
using System.Text.RegularExpressions;
using Dokime.Clients.FilesResources;
using Harmos.Plugins;

namespace Dokime.Templates;

/// <summary>One complete line a followed file gained, without its line ending.</summary>
public sealed record Line(string Path, string Text);

/// <summary>What a text observer samples: how many pattern hits the new lines held.</summary>
[Row(Package = "dokime.sdk")]
public sealed class LogHits : Stream<LogHits>
{
  [Field("Matches")]
  public long Hits
  {
    get; init;
  }
}

/// <summary>One pattern hit: the pattern's name, the file and line it matched, and the named groups that took part.</summary>
[Row(Package = "dokime.sdk")]
public sealed class LogMatch : Record<LogMatch>
{
  [Field("Pattern")]
  public string Pattern { get; init; } = "";
  [Field("File")]
  public string File { get; init; } = "";
  [Field("Line")]
  public string Line { get; init; } = "";
  [Field("Groups")]
  public IReadOnlyDictionary<string, string> Groups { get; init; } = new Dictionary<string, string>();
}

/// <summary>Follows source files and searches every complete line they gain, as in
/// <c>class DeviceLog : TextObserver&lt;DeviceLog&gt;</c>.</summary>
/// <remarks>Each hit of a pattern becomes one record of <see cref="Matches"/>, and each sample counts the hits. Lines decode as UTF-8. The
/// class names its stream; <c>[Row("Device Log", Identifier = "device")]</c> states another label or identifier.</remarks>
public abstract class TextObserver<T> : Observer<LogHits> where T : TextObserver<T>
{
  // An Unfinished Line Is Handed Over Once It Holds This Many Bytes, So a File Without Newlines Never Stalls.
  private const int LineLimit = 1 << 20;
  private static readonly RowAttribute Named = typeof(T).GetCustomAttribute<RowAttribute>() ?? new();
  private readonly Follow follow = new();
  private readonly Dictionary<string, MemoryStream> partial = [];
  private IReadOnlyList<(string Name, Regex Pattern)>? compiled;

  /// <summary>The hits it samples, as in <c>DeviceLog.Stream.Field(row => row.Hits)</c>.</summary>
  public static StreamType<LogHits> Stream
  {
    get;
  } =
    LogHits.Named(Named.Label.Length == 0 ? AuthorNames.Label(typeof(T).Name, "") : Named.Label, Identifiers.Build(typeof(T).Name, Named.Identifier));
  /// <summary>The matches it writes, as in <c>context.Records(DeviceLog.Matches)</c>.</summary>
  public static RecordType<LogMatch> Matches { get; } = LogMatch.Named($"{Stream.Label} Match", $"{Stream.Identifier}.match");

  /// <summary>The files it follows.</summary>
  public abstract Source Source
  {
    get;
  }
  /// <summary>Pattern names with the .NET regular expressions searched in every line, as in <c>["error"] = @"ERROR (?&lt;code>\d+)"</c>.</summary>
  /// <remarks>The plugin refuses to load with a pattern that does not compile.</remarks>
  public virtual IReadOnlyDictionary<string, string> Patterns => new Dictionary<string, string>();
  public sealed override IReadOnlyList<StreamType> Streams => [Stream];
  internal sealed override IReadOnlyList<RecordType> Written => [Matches, .. Records];

  /// <summary>Handles the lines the files gained since the previous sample; override it to do so another way.</summary>
  public virtual async Task<LogHits> SampleAsync(Dokime.Operations.Context context, IReadOnlyList<Line> lines, CancellationToken cancellationToken = default)
  {
    var hits = 0L;
    foreach (var line in lines)
      foreach (var (name, pattern) in compiled ??= Compile())
      {
        if (pattern.Match(line.Text) is not { Success: true } found)
          continue;
        var groups = found.Groups.Values.Where(group => group.Success && !int.TryParse(group.Name, out _)).ToDictionary(group => group.Name, group => group.Value);
        await context.RecordAsync(new LogMatch { Pattern = name, File = line.Path, Line = line.Text, Groups = groups }, Matches, cancellationToken: cancellationToken);
        hits++;
      }
    return new()
    {
      Hits = hits
    };
  }
  public sealed override async Task<LogHits> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default) =>
    await SampleAsync(context, Split(await follow.ReadAsync(context, Source, cancellationToken)), cancellationToken);

  internal sealed override void Register(Registrar registrar, IReadOnlyList<string> streams, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context)
  {
    Compile();
    base.Register(registrar, streams, create, context);
  }
  internal sealed override Task EndAsync()
  {
    follow.Retire();
    return CloseAsync();
  }

  private (string, Regex)[] Compile() => [.. Patterns.Select(pattern =>
  {
    try
    {
      return (pattern.Key, new Regex(pattern.Value, RegexOptions.CultureInvariant));
    }
    catch (ArgumentException error)
    {
      throw new ArgumentException($"Declare Text Observer {typeof(T).Name}: Supply a Valid Regular Expression for {pattern.Key}: {error.Message}", error);
    }
  })];

  /// <summary>Complete lines of each file; a truncated or replaced file drops its partial line.</summary>
  private List<Line> Split(IReadOnlyList<FollowedChunk> chunks)
  {
    var lines = new List<Line>();
    foreach (var chunk in chunks)
    {
      if (!partial.TryGetValue(chunk.Path, out var held))
        partial[chunk.Path] = held = new();
      if (chunk.HasChange && chunk.Change is CaptureGapReason.Truncated or CaptureGapReason.Replaced)
        held.SetLength(0);
      var data = chunk.Data.Span;
      for (var end = data.IndexOf((byte)'\n'); end >= 0; end = data.IndexOf((byte)'\n'))
      {
        held.Write(data[..end]);
        data = data[(end + 1)..];
        Take(held.Length > 0 && held.GetBuffer()[held.Length - 1] == '\r' ? 1 : 0);
      }
      held.Write(data);
      if (held.Length >= LineLimit)
        Take(0);

      void Take(int ending)
      {
        lines.Add(new(chunk.Path, Encoding.UTF8.GetString(held.GetBuffer(), 0, (int)held.Length - ending)));
        held.SetLength(0);
      }
    }
    return lines;
  }
}

/// <summary>Follows one source file and samples the bytes it gained, as in <c>class TraceObserver : BinaryObserver&lt;Trace&gt;</c>.</summary>
/// <remarks><typeparamref name="T"/> is one stream or a tuple of several, as in <see cref="Observer{T}"/>.</remarks>
public abstract class BinaryObserver<T> : Observer<T>
{
  private readonly Follow follow = new();
  /// <summary>The one file it follows: a path without <c>include</c>, or <c>newest</c> with one include.</summary>
  public abstract Source Source
  {
    get;
  }
  /// <summary>Handles the bytes the file gained since the previous sample.</summary>
  public abstract Task<T> SampleAsync(Dokime.Operations.Context context, byte[] data, CancellationToken cancellationToken = default);
  public sealed override async Task<T> SampleAsync(Dokime.Operations.Context context, CancellationToken cancellationToken = default)
  {
    var data = new MemoryStream();
    foreach (var chunk in await follow.ReadAsync(context, Source, cancellationToken))
      data.Write(chunk.Data.Span);
    return await SampleAsync(context, data.ToArray(), cancellationToken);
  }

  internal sealed override void Register(Registrar registrar, IReadOnlyList<string> streams, Func<Observer> create, Func<Harmos.Plugins.Context, Dokime.Operations.Context> context)
  {
    // Newest Keeps One File per Include, So Only a Single Include Narrows to One File.
    if (Source.ToWire() is { Include.Count: > 0 } source && !(source.Newest && source.Include.Count == 1))
      throw new ArgumentException($"Declare Binary Observer {GetType().Name}: Give It One File, a Path Without include or newest With One include");
    base.Register(registrar, streams, create, context);
  }
  internal sealed override Task EndAsync()
  {
    follow.Retire();
    return CloseAsync();
  }
}

/// <summary>A host follow opened on the first sample; a sampling period cannot reach the host as it ends, so the plugin's next follower
/// sample closes it.</summary>
internal sealed class Follow
{
  private ulong? identifier;
  private ConcurrentStack<ulong>? retired;

  internal async Task<IReadOnlyList<FollowedChunk>> ReadAsync(Dokime.Operations.Context context, Source source, CancellationToken cancellationToken)
  {
    var follows = context.Host.Files.Follows;
    retired = context.Plugin.Adapter.Retired;
    while (retired.TryPop(out var ended))
      await follows.Close(ended, cancellationToken: cancellationToken);
    identifier ??= await follows.Open(source.ToWire(), cancellationToken: cancellationToken);
    return await follows.Read(identifier.Value, cancellationToken: cancellationToken);
  }
  internal void Retire()
  {
    if (identifier is { } open)
      retired!.Push(open);
    identifier = null;
  }
}
