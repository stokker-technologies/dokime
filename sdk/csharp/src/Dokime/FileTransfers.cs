// SPDX-License-Identifier: Apache-2.0

using System.Security.Cryptography;
using Dokime.Clients.FilesResources;
using Dokime.Plugins;
using Google.Protobuf;
using Grpc.Core;
using Harmos;
using Dokime.Transport;

namespace Dokime;

/// <summary>What a file holds: bytes in memory, or a file on disk, which is sent in parts and never read whole.</summary>
public readonly struct ArtifactContent
{
  private readonly byte[]? bytes;
  private readonly FileInfo? file;

  private ArtifactContent(byte[]? bytes, FileInfo? file) => (this.bytes, this.file) = (bytes, file);

  public static implicit operator ArtifactContent(byte[] bytes) => new(bytes, null);
  public static implicit operator ArtifactContent(FileInfo file) => new(null, file);

  internal System.IO.Stream Open() => file is null ? new MemoryStream(bytes ?? [], writable: false) : file.OpenRead();
}

internal static class FileTransfers
{
  internal static Task<FileReference> UploadAsync(this FilesResource files, ArtifactContent content, string scope, string identity,
      CallOptions context, CallOptions cleanup) =>
    UploadAsync(content, scope, context.CancellationToken,
      metadata => files.Uploads.Create(metadata, identity + "/create", context),
      (upload, offset, data) => files.Uploads.Append(upload, offset, data, identity + $"/append/{offset}", context),
      (upload, length, digest) => files.Uploads.Publish(upload, length, digest, identity + "/publish", context),
      upload => files.Uploads.Delete(upload, identity + "/abandon", cleanup));

  internal static Task<FileReference> UploadAsync(this HostFilesResource files, ArtifactContent content, string scope, string identity,
      CancellationToken cancellationToken) =>
    UploadAsync(content, scope, cancellationToken,
      metadata => files.Uploads.Create(metadata, request_id: identity + "/create", cancellationToken: cancellationToken),
      (upload, offset, data) => files.Uploads.Append(upload, offset, data, request_id: identity + $"/append/{offset}", cancellationToken: cancellationToken),
      (upload, length, digest) => files.Uploads.Publish(upload, length, digest, request_id: identity + "/publish", cancellationToken: cancellationToken),
      upload => files.Uploads.Delete(upload, request_id: identity + "/abandon"));

  private static async Task<FileReference> UploadAsync(ArtifactContent content, string scope, CancellationToken cancellationToken,
    Func<FileMetadata, Task<UploadsCreateResponse>> create,
    Func<Upload, ulong, ByteString, Task<UploadsAppendResponse>> append,
    Func<Upload, ulong, ByteString, Task<UploadsPublishResponse>> publish,
    Func<Upload, Task<UploadsDeleteResponse>> delete)
  {
    await using var source = content.Open();
    var expected = (ulong)source.Length;
    var created = await create(new FileMetadata { Scope = scope, ExpectedLength = expected });
    var upload = created.Upload ?? throw new InvalidDataException("Upload File: Missing Upload");
    try
    {
      if (created.ChunkBytes == 0 || created.ChunkBytes >= created.MessageBytes || created.ChunkBytes > int.MaxValue)
        throw new InvalidDataException("Upload File: Invalid Transfer Limits");
      var buffer = new byte[(int)created.ChunkBytes];
      using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
      ulong offset = 0;
      while (true)
      {
        var size = await source.ReadAsync(buffer, cancellationToken).ConfigureAwait(false);
        if (size == 0)
          break;
        var reply = await append(upload, offset, ByteString.CopyFrom(buffer, 0, size)).ConfigureAwait(false);
        offset = checked(offset + (ulong)size);
        if (reply.Upload is not { } accepted || accepted.AcceptedLength != offset)
          throw new InvalidDataException("Upload File: Invalid Accepted Offset");
        upload = accepted;
        digest.AppendData(buffer, 0, size);
      }
      if (offset != expected)
        throw new InvalidDataException("Upload File: Its Size Changed While It Was Read; Publish It Once Nothing Writes to It");
      var hash = ByteString.CopyFrom(digest.GetHashAndReset());
      var result = await publish(upload, offset, hash).ConfigureAwait(false);
      var published = result.Upload ?? throw new InvalidDataException("Upload File: Missing Published Reference");
      if (published.Length != offset || published.Sha256 != hash)
        throw new InvalidDataException("Upload File: Published Length or SHA-256 Changed");
      return published;
    }
    catch (Exception failure)
    {
      try
      {
        await delete(upload).ConfigureAwait(false);
      }
      catch (Exception cleanup)
      {
        throw new AggregateException("Upload File: Transfer and Abandon Failed", failure, cleanup);
      }
      throw;
    }
  }
}
