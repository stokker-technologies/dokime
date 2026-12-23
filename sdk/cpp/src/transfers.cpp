/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
#include <algorithm>
#include <fstream>
#include <memory>

// Third Party Imports
#include <openssl/evp.h>

#include "harmos/client_transport.hpp"

// Local Imports
#include "dokime/detail/transfers.hpp"

using std::invalid_argument;
using std::move;
using std::optional;
using std::runtime_error;
using std::string;
using std::to_string;
using std::uint8_t;
using std::vector;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

namespace dokime::detail {
harmos::FileReference upload(const UploadOperations &uploads, const ArtifactContent &content, harmos::FileMetadata metadata,
                             const string &identity) {
  const auto *bytes = std::get_if<vector<uint8_t>>(&content);
  std::ifstream file;
  if (!bytes) {
    file.open(std::get<std::filesystem::path>(content), std::ios::binary);
    if (!file)
      throw invalid_argument("Upload Content: Select a Readable File, Not " + std::get<std::filesystem::path>(content).string());
  }
  const std::uint64_t size = bytes ? bytes->size() : std::filesystem::file_size(std::get<std::filesystem::path>(content));
  metadata.set_expected_length(size);
  std::unique_ptr<EVP_MD_CTX, decltype(&EVP_MD_CTX_free)> hash(EVP_MD_CTX_new(), EVP_MD_CTX_free);
  if (!hash || EVP_DigestInit_ex(hash.get(), EVP_sha256(), nullptr) != 1)
    throw runtime_error("Upload Content: Start SHA-256");
  const auto created = uploads.create(metadata, identity + "/create");
  auto handle = created.upload();
  bool published = false;
  try {
    if (!created.has_upload() || !created.chunk_bytes() || created.chunk_bytes() >= created.message_bytes())
      throw runtime_error("Upload Content: Read a Valid Upload Handle and Host Transfer Limits");
    for (std::uint64_t offset = 0; offset < size;) {
      const auto length = static_cast<std::size_t>(std::min<std::uint64_t>(created.chunk_bytes(), size - offset));
      string chunk(length, '\0');
      if (bytes)
        std::copy_n(bytes->begin() + static_cast<std::ptrdiff_t>(offset), length, chunk.begin());
      else if (!file.read(chunk.data(), static_cast<std::streamsize>(length)))
        throw runtime_error("Upload Content: Its Size Changed While It Was Read; Publish It Once Nothing Writes to It");
      if (EVP_DigestUpdate(hash.get(), chunk.data(), chunk.size()) != 1)
        throw runtime_error("Upload Content: Update SHA-256");
      const auto result = uploads.append(handle, offset, chunk, identity + "/append/" + to_string(offset));
      if (!result.has_upload() || result.upload().id() != handle.id() ||
          result.upload().history().SerializeAsString() != handle.history().SerializeAsString() ||
          result.upload().writer_generation() != handle.writer_generation() || result.upload().accepted_length() != offset + length)
        throw runtime_error("Upload Content: Preserve the Acknowledged Upload Fence and Offset");
      handle = result.upload();
      offset += length;
    }
    if (!bytes && file.peek() != std::ifstream::traits_type::eof())
      throw runtime_error("Upload Content: Its Size Changed While It Was Read; Publish It Once Nothing Writes to It");
    unsigned char finished[EVP_MAX_MD_SIZE];
    unsigned int finished_size = 0;
    if (EVP_DigestFinal_ex(hash.get(), finished, &finished_size) != 1)
      throw runtime_error("Upload Content: Finish SHA-256");
    const string digest(reinterpret_cast<const char *>(finished), finished_size);
    const auto result = uploads.publish(handle, size, digest, identity + "/publish");
    published = true;
    if (!result.has_upload() || result.upload().length() != size || result.upload().sha256() != digest)
      throw runtime_error("Upload Content: Read the Published Content Length and Digest");
    return result.upload();
  } catch (...) {
    const auto cause = std::current_exception();
    if (!published && created.has_upload()) {
      try {
        uploads.abandon(handle, identity + "/abandon");
      } catch (...) {
        std::throw_with_nested(runtime_error("Upload Content: Resolve the Failed Upload Cleanup"));
      }
    }
    std::rethrow_exception(cause);
  }
}
string mutation_identity(optional<string> request_id) {
  if (request_id && request_id->empty())
    throw invalid_argument("Mutate Resource: Supply a Nonempty Request Identity");
  return request_id ? *request_id : harmos::detail::request_id();
}
Note note_value(const OperatorNote &value) {
  Note note{value.note_id(), value.message(), {}, instant(value.created_at()), value.scope().cycle_id(), {}};
  if (value.has_author())
    note.author = value.author();
  if (!value.scope().execution_id().empty())
    note.execution = value.scope().execution_id();
  return note;
}
Artifact artifact_value(const ArtifactMetadata &value) {
  Artifact result;
  result.identifier = value.artifact_id();
  result.name = value.filename();
  result.mime = value.content_type();
  result.size_bytes = value.size_bytes();
  if (value.sha256().size() != 64)
    throw runtime_error("Read Artifact: Obtain a Complete SHA-256 Digest");
  for (std::size_t index = 0; index < value.sha256().size(); index += 2) {
    const auto pair = value.sha256().substr(index, 2);
    if (pair.find_first_not_of("0123456789abcdefABCDEF") != string::npos)
      throw runtime_error("Read Artifact: Obtain a Hexadecimal SHA-256 Digest");
    result.sha256.push_back(static_cast<uint8_t>(std::stoul(pair, nullptr, 16)));
  }
  if (!value.scope().cycle_id().empty())
    result.cycle = value.scope().cycle_id();
  if (!value.scope().execution_id().empty())
    result.execution = value.scope().execution_id();
  result.caption = value.caption();
  return result;
}
} // namespace dokime::detail

/* === Private Functions === */

/* === Entry Point === */
