/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Text.Json;

namespace Dokime;

/// <summary>A .pair File: Where One Host Listens, Its Pinned Certificate and the Access Key That Proves a Pairing.</summary>
/// <remarks>Every field is required. HTTPS endpoints need the pinned certificate; a plain HTTP pairing sets the certificate and key to null.</remarks>
internal sealed record Pairing(IReadOnlyList<string> Endpoints, string BackendIdentifier, string Label, string? CertificatePem, string? AccessKey)
{
  /// <summary>The Largest .pair File Any Client Reads.</summary>
  internal const int Bytes = 1_048_576;
  private static readonly string[] Fields = ["version", "endpoints", "backend_identifier", "label", "certificate_pem", "access_key"];

  internal static async Task<Pairing> ReadAsync(string path, CancellationToken cancellationToken)
  {
    if (!path.EndsWith(".pair", StringComparison.Ordinal))
      throw Invalid("Select a .pair File");
    await using var source = System.IO.File.OpenRead(path);
    var content = new byte[Bytes + 1];
    var length = 0;
    int read;
    while (length < content.Length && (read = await source.ReadAsync(content.AsMemory(length), cancellationToken)) > 0)
      length += read;
    if (length > Bytes)
      throw Invalid("Export a File Smaller Than 1 MiB");
    Pairing pairing;
    try
    {
      using var document = JsonDocument.Parse(content.AsMemory(0, length));
      var root = document.RootElement;
      if (root.ValueKind != JsonValueKind.Object || root.EnumerateObject().Select(field => field.Name).Order(StringComparer.Ordinal)
          .SequenceEqual(Fields.Order(StringComparer.Ordinal)) is false || !root.GetProperty("version").TryGetUInt32(out var version) || version != 1)
        throw Invalid("Export a Version 1 Pairing");
      pairing = new Pairing(root.GetProperty("endpoints").EnumerateArray().Select(Text).ToArray(), Text(root.GetProperty("backend_identifier")),
        Text(root.GetProperty("label")), Optional(root.GetProperty("certificate_pem")), Optional(root.GetProperty("access_key")));
    }
    catch (Exception error) when (error is JsonException or InvalidOperationException)
    {
      throw Invalid($"Export a Version 1 Pairing: {error.Message}");
    }
    finally
    {
      Array.Clear(content);
    }
    pairing.Validate();
    return pairing;
  }

  internal void Validate()
  {
    if (Endpoints.Count is < 1 or > 32 || Endpoints.Distinct(StringComparer.Ordinal).Count() != Endpoints.Count
        || BackendIdentifier.Length == 0 || System.Text.Encoding.UTF8.GetByteCount(BackendIdentifier) > 128
        || BackendIdentifier.Any(character => char.IsWhiteSpace(character) || char.IsControl(character))
        || string.IsNullOrWhiteSpace(Label) || System.Text.Encoding.UTF8.GetByteCount(Label) > 256 || Label.Any(char.IsControl)
        || AccessKey is not null && (AccessKey.Length is < 32 or > 4096 || AccessKey.Any(character => character is < '!' or > '~')))
      throw Invalid("Export a Valid Version 1 Pairing With Distinct Endpoints and Valid Identity");
    foreach (var endpoint in Endpoints)
      if (Client.Endpoint(endpoint).Scheme == "https" && string.IsNullOrEmpty(CertificatePem))
        throw Invalid("Export a Pairing That Pins Its HTTPS Certificate");
  }

  private static string Text(JsonElement value) =>
    value.ValueKind == JsonValueKind.String ? value.GetString()! : throw new InvalidOperationException("Give Each Field a JSON String");

  private static string? Optional(JsonElement value) => value.ValueKind == JsonValueKind.Null ? null : Text(value);

  private static ArgumentException Invalid(string message) => new($"Read Pairing: {message}");
}
