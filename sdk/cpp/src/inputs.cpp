// SPDX-License-Identifier: Apache-2.0

/* === Imports === */

#include "inputs.hpp"
#include "dokime/configuration.hpp"
#include "dokime/detail/transfers.hpp"
#include "dokime/operations.hpp"
#include "dokime/plugin/v1/files.pb.h"
#include <algorithm>
#include <fstream>
#include <openssl/evp.h>
#ifdef _WIN32
#include <windows.h>
#endif

namespace fs = std::filesystem;
using dokime::detail::configuration::environment;
using std::invalid_argument;
using std::runtime_error;
using std::string;

namespace dokime {
namespace {

/* === Private Functions === */

fs::path utf8(const string &text) {
  return std::u8string(text.begin(), text.end());
}

fs::path plugin_root() {
  if (auto root = environment("DOKIME_PLUGIN_ROOT"); root && !root->empty())
    return fs::canonical(*root);
#ifdef _WIN32
  std::wstring buffer(32768, L'\0');
  const auto count = GetModuleFileNameW(nullptr, buffer.data(), static_cast<DWORD>(buffer.size()));
  if (!count || count == buffer.size())
    throw runtime_error("Locate Plugin: Set DOKIME_PLUGIN_ROOT");
  const auto executable = fs::canonical(buffer.substr(0, count));
#else
  const auto executable = fs::canonical("/proc/self/exe");
#endif
  for (auto dir = executable.parent_path(); dir != dir.root_path(); dir = dir.parent_path())
    if (fs::is_regular_file(dir / "dokime.toml") || fs::is_regular_file(dir / "dokime.json"))
      return dir;
  throw runtime_error("Locate Plugin: Set DOKIME_PLUGIN_ROOT");
}

fs::path asset(const string &name) {
  const auto relative = utf8(name);
  if (!name.starts_with("assets/") || name.find_first_of("\\:") != string::npos || name.find('\0') != string::npos ||
      std::find(relative.begin(), relative.end(), "..") != relative.end())
    throw invalid_argument("Use a Relative Forward-Slash Asset Path");
  const auto root = plugin_root();
  const auto assets = fs::canonical(root / "assets");
  const auto path = fs::canonical(root / relative);
  auto inside = [](const fs::path &child, const fs::path &parent) {
    const auto suffix = child.lexically_relative(parent);
    return !suffix.empty() && *suffix.begin() != ".." && suffix != ".";
  };
  if (!inside(assets, root) || !inside(path, assets) || !fs::is_regular_file(path))
    throw invalid_argument("Use a File Under assets/");
  return path;
}

string sha256(const fs::path &path) {
  std::ifstream stream(path, std::ios::binary);
  std::unique_ptr<EVP_MD_CTX, decltype(&EVP_MD_CTX_free)> hash(EVP_MD_CTX_new(), EVP_MD_CTX_free);
  if (!stream || !hash || EVP_DigestInit_ex(hash.get(), EVP_sha256(), nullptr) != 1)
    throw runtime_error("Hash Input: Open the File for SHA-256");
  char buffer[16384];
  while (stream.read(buffer, sizeof(buffer)) || stream.gcount())
    if (EVP_DigestUpdate(hash.get(), buffer, static_cast<size_t>(stream.gcount())) != 1)
      throw runtime_error("Hash Input: Update SHA-256");
  unsigned char bytes[EVP_MAX_MD_SIZE];
  unsigned int length = 0;
  if (!stream.eof() || stream.bad() || EVP_DigestFinal_ex(hash.get(), bytes, &length) != 1 || length != 32)
    throw runtime_error("Hash Input: Read the Complete File");
  return string(reinterpret_cast<char *>(bytes), length);
}

fs::path cache(const FileValue &input) {
  const auto &name = input.name();
  if (input.sha256().size() != 32 || !input.has_file() || input.file().sha256() != input.sha256() ||
      input.file().length() != input.size_bytes() || name.find_first_not_of(" \t\r\n") == string::npos || name == "." || name == ".." ||
      name.find_first_of("/\\:") != string::npos || name.find('\0') != string::npos)
    throw invalid_argument("Read Input: Supply a Published File With a Safe Name and Verified Digest");
#ifdef _WIN32
  auto root = environment("LOCALAPPDATA");
  const auto home = "USERPROFILE";
#else
  auto root = environment("XDG_CACHE_HOME");
  const auto home = "HOME";
#endif
  if (!root || root->empty()) {
    auto user = environment(home);
    if (!user || user->empty())
      throw runtime_error("Read Input: Configure a User Cache");
    root = *user + "/.cache";
  }
  return fs::path(*root) / "dokime/inputs" / File(input).digest() / utf8(name);
}

void protect(const fs::path &path) {
  fs::permissions(path, fs::perms::owner_write | fs::perms::group_write | fs::perms::others_write, fs::perm_options::remove);
}
} // namespace

/* === Public Functions === */

File File::uploaded(string name, harmos::FileReference reference) {
  FileValue value;
  value.set_name(std::move(name));
  *value.mutable_file() = std::move(reference);
  return File(std::move(value));
}

string File::digest() const {
  string result;
  constexpr auto digits = "0123456789abcdef";
  for (unsigned char byte : value_.sha256().empty() ? value_.file().sha256() : value_.sha256()) {
    result += digits[byte >> 4];
    result += digits[byte & 15];
  }
  return result;
}

fs::path File::path() const {
  if (!execution_)
    throw std::logic_error("Read Input: Open Its Path in an Execution Handler After Materialization");
  return cache(value_);
}

std::optional<File> File::read(const TestCase &test_case, const string &identifier, bool execution) {
  const auto it = test_case.parameters().find(identifier);
  if (it == test_case.parameters().end())
    return std::nullopt;
  if (!it->second.has_file())
    throw invalid_argument("Read Parameter " + identifier + ": Supply a File");
  File file(it->second.file());
  file.execution_ = execution;
  return file;
}

string detail::media_type(const fs::path &path) {
  auto extension = path.extension().u8string();
  for (auto &letter : extension)
    if (letter >= 'A' && letter <= 'Z')
      letter += 'a' - 'A';
  if (extension == u8".xml")
    return "application/xml";
  if (extension == u8".json")
    return "application/json";
  if (extension == u8".txt")
    return "text/plain";
  if (extension == u8".csv")
    return "text/csv";
  return "application/octet-stream";
}

void detail::register_inputs(Registrar &registrar, const string &identifier, Suites &suites) {
  std::map<string, fs::path> assets;
  for (auto &suite : *suites.mutable_suites())
    for (auto &item : *suite.mutable_templates())
      for (auto &parameter : *item.mutable_parameters()) {
        if (parameter.type() != VALUE_TYPE_FILE || !parameter.has_expression())
          continue;
        const auto action = "Declare File Parameter " + parameter.metadata().identifier() + ": ";
        if (!parameter.expression().literal().has_file())
          throw invalid_argument(action + "Use a Literal Asset");
        auto &value = *parameter.mutable_expression()->mutable_literal()->mutable_file();
        const auto name = value.name();
        try {
          const auto path = asset(name);
          auto filename = path.filename().u8string();
          value.Clear();
          value.set_name(string(filename.begin(), filename.end()));
          value.set_sha256(sha256(path));
          value.set_size_bytes(fs::file_size(path));
          value.set_media_type(media_type(path));
          assets.emplace(value.sha256(), path);
        } catch (const std::exception &error) {
          throw invalid_argument(action + "Supply an Existing File Under assets/ at " + name + ": " + error.what());
        }
      }
  if (assets.empty())
    return;
  FilesContribution contribution;
  contribution.set_read(identifier + ".inputs.read");
  registrar.add(harmos::plugin::Operation<plugin::v1::FilesReadRequest, plugin::v1::FilesReadResponse>(
      contribution.read(), harmos::VISIBILITY_PROTECTED,
      [assets = std::move(assets)](harmos::plugin::Context &, const plugin::v1::FilesReadRequest &request) {
        auto it = assets.find(request.sha256());
        if (it == assets.end())
          throw invalid_argument("Read Default: Select a Declared Asset Digest");
        std::ifstream stream(it->second, std::ios::binary);
        if (!stream.seekg(static_cast<std::streamoff>(request.offset())))
          throw runtime_error("Read Default: Open the Declared Asset at the Requested Offset");
        plugin::v1::FilesReadResponse response;
        auto &data = *response.mutable_data();
        data.resize(std::min<std::uint64_t>(request.max_bytes(), 1024 * 1024));
        stream.read(data.data(), static_cast<std::streamsize>(data.size()));
        if (stream.bad())
          throw runtime_error("Read Default: Restore the Declared Asset");
        data.resize(static_cast<size_t>(stream.gcount()));
        return response;
      }));
  registrar.add(harmos::plugin::Contribution{contribution});
}

void detail::download_input(const FileValue &input, const std::function<string(std::uint64_t)> &read) {
  const auto path = cache(input);
  fs::create_directories(path.parent_path());
  auto verified = [&] {
    if (!fs::is_regular_file(path) || fs::file_size(path) != input.size_bytes() || sha256(path) != input.sha256())
      return false;
    protect(path);
    return true;
  };
  if (verified())
    return;
  const auto temporary = path.parent_path() / mutation_identity({});
  try {
    std::ofstream output;
    output.exceptions(std::ios::failbit | std::ios::badbit);
    output.open(temporary, std::ios::binary);
    for (std::uint64_t offset = 0; offset < input.size_bytes();) {
      auto bytes = read(offset);
      if (bytes.empty() || bytes.size() > input.size_bytes() - offset)
        throw runtime_error("Read Input: Restore the Complete Bytes of " + input.name());
      output.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
      offset += bytes.size();
    }
    output.close();
    if (sha256(temporary) != input.sha256())
      throw runtime_error("Read Input: Restore the SHA-256 Digest of " + input.name());
    protect(temporary);
    std::error_code error;
    fs::rename(temporary, path, error);
    if (!error)
      return;
    // Windows Refuses to Replace a Read-Only Winner.
    if (!verified()) {
#ifdef _WIN32
      if (fs::is_regular_file(path)) {
        fs::permissions(path, fs::perms::owner_write, fs::perm_options::add);
        fs::rename(temporary, path, error);
        if (!error)
          return;
      }
#endif
      if (!verified())
        throw fs::filesystem_error("Read Input: Publish the Verified Copy", temporary, path, error);
    }
  } catch (...) {
    std::error_code ignored;
    fs::permissions(temporary, fs::perms::owner_write, fs::perm_options::add, ignored);
    fs::remove(temporary, ignored);
    throw;
  }
  fs::permissions(temporary, fs::perms::owner_write, fs::perm_options::add);
  fs::remove(temporary);
}
} // namespace dokime
