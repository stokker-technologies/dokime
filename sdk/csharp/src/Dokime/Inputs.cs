// SPDX-License-Identifier: Apache-2.0

using System.Security.Cryptography;
using Google.Protobuf;
using Harmos;
using Harmos.Plugins;
using IOFile = System.IO.File;

namespace Dokime.Templates
{
  /// <summary>A file parameter with a verified local path during execution.</summary>
  public sealed class File
  {
    private readonly string? path;
    internal FileValue Value
    {
      get;
    }
    public string Name => Value.Name;
    public string Digest => Convert.ToHexStringLower((Value.Sha256.IsEmpty && Value.File is not null ? Value.File.Sha256 : Value.Sha256).Span);
    public string Path => path ?? throw new InvalidOperationException("Read Input: Open Its Path in an Execution Handler After Materialization");

    public static File Uploaded(string name, FileReference file) => new(new FileValue { Name = name, File = file });

    internal File(FileValue value, string? path = null)
    {
      Value = value.Clone();
      this.path = path;
    }

    internal static File? Read(TestCase testCase, string identifier, bool execution)
    {
      if (!testCase.Parameters.TryGetValue(identifier, out var parameter))
        return null;
      var value = parameter.File ?? throw new ArgumentException($"Read Parameter {identifier}: Supply a File");
      return new File(value, execution ? Plugins.Inputs.Cache(value) : null);
    }
  }
}

namespace Dokime
{
  public sealed partial class TestCase
  {
    public Templates.File? File(string identifier) => Templates.File.Read(this, identifier, execution: false);
  }
}

namespace Dokime.Plugins
{
  internal static class Inputs
  {
    internal static void Register(Registrar registrar, string identifier, Suites section)
    {
      var assets = new Dictionary<ByteString, string>();
      foreach (var parameter in section.Suites_.SelectMany(s => s.Templates).SelectMany(t => t.Parameters))
      {
        if (parameter.Type != ValueType.File || parameter.Expression is null)
          continue;
        var id = parameter.Metadata.Identifier;
        var literal = parameter.Expression.Literal;
        var asset = literal?.File?.Name ?? throw new ArgumentException($"Declare File Parameter {id}: Use a Literal Asset");
        try
        {
          var path = Asset(asset);
          using var stream = IOFile.OpenRead(path);
          var digest = ByteString.CopyFrom(SHA256.HashData(stream));
          literal.File = new FileValue
          {
            Name = Path.GetFileName(path),
            Sha256 = digest,
            SizeBytes = (ulong)stream.Length,
            MediaType = Path.GetExtension(path).ToLowerInvariant() switch
            {
              ".xml" => "application/xml",
              ".json" => "application/json",
              ".txt" => "text/plain",
              ".csv" => "text/csv",
              _ => "application/octet-stream"
            }
          };
          assets[digest] = path;
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or ArgumentException or NotSupportedException)
        {
          throw new ArgumentException($"Declare File Parameter {id}: Supply an Existing File Under assets/ at {asset}", error);
        }
      }
      if (assets.Count == 0)
        return;
      var contribution = new FilesContribution { Read = $"{identifier}.inputs.read" };
      registrar.Register(new Operation<FilesReadRequest, FilesReadResponse>(contribution.Read, Visibility.Protected), async (raw, request) =>
      {
        if (!assets.TryGetValue(request.Sha256, out var path))
          throw new ArgumentException("Read Default: Select a Declared Asset Digest");
        await using var stream = IOFile.OpenRead(path);
        stream.Position = checked((long)request.Offset);
        var bytes = new byte[Math.Min(request.MaxBytes, 1024 * 1024)];
        var count = await stream.ReadAsync(bytes, raw.CancellationToken);
        return new FilesReadResponse { Data = ByteString.CopyFrom(bytes, 0, count) };
      });
      registrar.Register(contribution);
    }

    private static string Asset(string asset)
    {
      if (!asset.StartsWith("assets/", StringComparison.Ordinal) || asset.IndexOfAny(['\\', ':', '\0']) >= 0 || asset.Split('/').Contains(".."))
        throw new ArgumentException("Use a Relative Forward-Slash Asset Path");
      var configured = Environment.GetEnvironmentVariable("DOKIME_PLUGIN_ROOT");
      var root = new DirectoryInfo(string.IsNullOrEmpty(configured) ? AppContext.BaseDirectory : configured);
      if (string.IsNullOrEmpty(configured))
        while (!IOFile.Exists(Path.Combine(root.FullName, "dokime.toml")) && !IOFile.Exists(Path.Combine(root.FullName, "dokime.json")))
          root = root.Parent ?? throw new IOException("Locate Plugin: Set DOKIME_PLUGIN_ROOT");
      var project = Resolve(root.FullName);
      var assets = Resolve(Path.Combine(project, "assets"));
      var path = Resolve(Path.Combine(project, asset));
      if (!Inside(project, assets) || !Inside(assets, path) || !IOFile.Exists(path))
        throw new IOException("Use a File Under assets/");
      return path;

      static bool Inside(string parent, string child)
      {
        var relative = Path.GetRelativePath(parent, child);
        return !Path.IsPathRooted(relative) && relative != "." && relative.Split(Path.DirectorySeparatorChar)[0] != "..";
      }
    }

    // Resolve Directory Links Too, Including Links in a Target's Parent Path.
    private static string Resolve(string path, int depth = 0)
    {
      if (depth > 40)
        throw new IOException("Resolve Asset: Remove Circular Links");
      var full = Path.GetFullPath(path);
      var current = Path.GetPathRoot(full)!;
      foreach (var part in full[current.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
      {
        current = Path.Combine(current, part);
        if (IOFile.GetAttributes(current).HasFlag(FileAttributes.ReparsePoint))
        {
          var target = IOFile.ResolveLinkTarget(current, returnFinalTarget: false) ?? throw new IOException("Resolve Asset: Check the Link Target");
          current = Resolve(target.FullName, depth + 1);
        }
      }
      return current;
    }

    internal static string Cache(FileValue value)
    {
      if (value.Sha256.Length != 32 || value.File is null || value.File.Sha256 != value.Sha256 || value.File.Length != value.SizeBytes ||
          string.IsNullOrWhiteSpace(value.Name) || value.Name is "." or ".." || value.Name.IndexOfAny(['/', '\\', ':', '\0']) >= 0)
        throw new ArgumentException("Read Input: Supply a Published File With a Safe Name and Verified Digest");
      var root = Environment.GetEnvironmentVariable(OperatingSystem.IsWindows() ? "LOCALAPPDATA" : "XDG_CACHE_HOME");
      if (string.IsNullOrEmpty(root))
        root = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache");
      return Path.Combine(root, "dokime", "inputs", Convert.ToHexStringLower(value.Sha256.Span), value.Name);
    }

    internal static async Task PrepareAsync(Harmos.Plugins.Context raw, TestCase testCase)
    {
      foreach (var parameter in testCase.Parameters.Values)
        if (parameter.File is { } input)
          await DownloadAsync(input, async offset =>
            (await new Context(raw).Host.Files.Read(input.File, offset, 0, cancellationToken: raw.CancellationToken)).Data);
    }

    internal static async Task DownloadAsync(FileValue input, Func<ulong, Task<ByteString>> read)
    {
      var path = Cache(input);
      var folder = Directory.CreateDirectory(Path.GetDirectoryName(path)!);
      async Task<bool> Verified()
      {
        if (!IOFile.Exists(path))
          return false;
        await using var stream = IOFile.Open(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        if ((ulong)stream.Length != input.SizeBytes || !input.Sha256.Equals(ByteString.CopyFrom(await SHA256.HashDataAsync(stream))))
          return false;
        new FileInfo(path).IsReadOnly = true;
        return true;
      }
      if (await Verified())
        return;
      var temporary = Path.Combine(folder.FullName, Path.GetRandomFileName());
      try
      {
        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        await using (var stream = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None))
        {
          for (ulong offset = 0; offset < input.SizeBytes;)
          {
            var bytes = await read(offset);
            if (bytes.IsEmpty || (ulong)bytes.Length > input.SizeBytes - offset)
              throw new InvalidDataException($"Read Input: Restore the Complete Bytes of {input.Name}");
            hash.AppendData(bytes.Span);
            await stream.WriteAsync(bytes.Memory);
            offset += (ulong)bytes.Length;
          }
        }
        if (!input.Sha256.Span.SequenceEqual(hash.GetHashAndReset()))
          throw new InvalidDataException($"Read Input: Restore the SHA-256 Digest of {input.Name}");
        new FileInfo(temporary).IsReadOnly = true;
        for (var attempt = 0; ; attempt++)
        {
          try
          {
            IOFile.Move(temporary, path, overwrite: true);
            return;
          }
          catch (Exception error) when (OperatingSystem.IsWindows() && error is UnauthorizedAccessException or IOException)
          {
            // Windows Refuses to Replace a Read-Only Winner.
            if (await Verified())
              return;
            if (attempt != 0 || !IOFile.Exists(path))
              throw;
            new FileInfo(path).IsReadOnly = false;
          }
        }
      }
      finally
      {
        if (IOFile.Exists(temporary))
        {
          new FileInfo(temporary).IsReadOnly = false;
          IOFile.Delete(temporary);
        }
      }
    }
  }
}
