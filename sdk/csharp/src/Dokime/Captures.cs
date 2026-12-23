/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime.Operations;

namespace Dokime.Templates;

/// <summary>Files a capture or a followed file reads, as in <c>Source.Plugin("/var/log/device", include: ["*.log"])</c>.</summary>
/// <remarks>Without <c>include</c> the path is one file. <c>exclude</c> skips files an include selects, and <c>newest</c> keeps the
/// newest file of each include.</remarks>
public sealed class Source
{
  private readonly Harmos.Source message;
  private Source(Harmos.Source location, IReadOnlyList<string>? include, IReadOnlyList<string>? exclude, bool newest, Secret? secret)
  {
    message = location;
    message.Include.AddRange(include ?? []);
    message.Exclude.AddRange(exclude ?? []);
    message.Newest = newest;
    message.Secret = secret?.Identifier ?? "";
  }
  /// <summary>An absolute path on the plugin's machine.</summary>
  public static Source Plugin(string path, IReadOnlyList<string>? include = null, IReadOnlyList<string>? exclude = null, bool newest = false) =>
    new(new()
    {
      Plugin = path
    }, include, exclude, newest, null);
  /// <summary>An absolute path on the host's machine.</summary>
  public static Source Host(string path, IReadOnlyList<string>? include = null, IReadOnlyList<string>? exclude = null, bool newest = false) =>
    new(new()
    {
      Host = path
    }, include, exclude, newest, null);
  /// <summary>An <c>ftp://</c> or <c>ftps://</c> URL with the user name in it, reached from the host with a secret the plugin lists.</summary>
  public static Source Ftp(string url, IReadOnlyList<string>? include = null, IReadOnlyList<string>? exclude = null, bool newest = false, Secret? secret = null) =>
    new(new()
    {
      Ftp = url
    }, include, exclude, newest, secret);
  /// <summary>An absolute path on <c>user@host</c> or <c>user@host:port</c>, reached from a host built with SSH support.</summary>
  public static Source Ssh(string host, string path, IReadOnlyList<string>? include = null, IReadOnlyList<string>? exclude = null, bool newest = false, Secret? secret = null) =>
    new(new()
    {
      Ssh = new()
      {
        Host = host,
        Path = path
      }
    }, include, exclude, newest, secret);
  internal Harmos.Source ToWire() => message.Clone();
}

/// <summary>The artifacts a capture wrote, and the gaps where it missed bytes of a file.</summary>
public sealed record CaptureResult(IReadOnlyList<CapturedArtifact> Artifacts, IReadOnlyList<CaptureGap> Gaps);

/// <summary>A running stream or mirror. Any later handler of the execution stops it; otherwise the execution's end does.</summary>
public sealed class Capture
{
  private readonly ulong identifier;
  internal Capture(ulong identifier) => this.identifier = identifier;
  /// <summary>Takes a final pass and stops, as in <c>await capture.StopAsync(context)</c>.</summary>
  public async Task<CaptureResult> StopAsync(Context context, CancellationToken cancellationToken = default)
  {
    var reply = await context.Host.Files.Captures.Stop(identifier, cancellationToken: cancellationToken);
    return new(reply.Artifacts, reply.Gaps);
  }
}

public sealed partial class Context
{
  /// <summary>Copies the selected files once, as they are now, into artifacts under <paramref name="output"/>.</summary>
  public async Task<CaptureResult> CopyAsync(Source source, string output, CancellationToken cancellationToken = default)
  {
    var reply = await Host.Files.Captures.Copy(source.ToWire(), output, cancellationToken: cancellationToken);
    return new(reply.Artifacts, reply.Gaps);
  }
  /// <summary>Appends each selected file's new bytes to one growing artifact, every second unless <paramref name="interval"/> or the
  /// plugin Duration setting <paramref name="intervalSetting"/> states otherwise.</summary>
  public async Task<Capture> StreamAsync(Source source, string output, TimeSpan? interval = null, string intervalSetting = "", CancellationToken cancellationToken = default) =>
    new(await Host.Files.Captures.Stream(source.ToWire(), output, await IntervalMsAsync(output, interval, intervalSetting, cancellationToken), cancellationToken: cancellationToken));
  /// <summary>Copies every new or changed file whole, keeping one artifact per file with its latest version; the interval is
  /// stated as for <see cref="StreamAsync"/>.</summary>
  public async Task<Capture> MirrorAsync(Source source, string output, TimeSpan? interval = null, string intervalSetting = "", CancellationToken cancellationToken = default) =>
    new(await Host.Files.Captures.Mirror(source.ToWire(), output, await IntervalMsAsync(output, interval, intervalSetting, cancellationToken), cancellationToken: cancellationToken));

  private async Task<uint> IntervalMsAsync(string output, TimeSpan? interval, string setting, CancellationToken cancellationToken)
  {
    var every = interval ?? TimeSpan.FromSeconds(1);
    if (setting.Length > 0)
    {
      var settings = await new Harmos.Plugins.HostRoot(Transport).Plugins.Settings.List(cancellationToken: cancellationToken);
      every = settings.Value.Values.TryGetValue(setting, out var value) && value.ValueCase == Harmos.SettingValue.ValueOneofCase.Duration
        ? value.Duration.ToTimeSpan()
        : throw new ArgumentException($"Read Setting {setting}: Configure a Duration in the Plugin Settings");
    }
    return every.TotalMilliseconds is >= 1 and <= uint.MaxValue ? (uint)Math.Round(every.TotalMilliseconds)
      : throw new ArgumentException($"Start Capture {output}: Give an Interval From 1 ms to 49 Days");
  }
}
