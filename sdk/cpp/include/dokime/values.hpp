/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

/* === Imports === */

// Standard Library Imports
#include <chrono>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <map>
#include <optional>
#include <string>
#include <variant>
#include <vector>

// Third Party Imports
#include <harmos/messages.hpp>

// Local Imports
#include "dokime/messages.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime {
enum class ResultStatus { Unspecified, Pending, Passed, Failed, Blocked };
struct Outcome {
  ResultStatus status = ResultStatus::Pending;
  std::string attribution;
  std::string reason;
  std::optional<Termination> termination;
  std::optional<std::string> importer;
};
struct Progress {
  std::string phase;
  std::uint64_t completed = 0;
  std::uint64_t total = 0;
  std::string label;
  bool sealed = false;
};
struct Note {
  std::string identifier;
  std::string text;
  std::optional<std::string> author;
  std::chrono::sys_time<std::chrono::nanoseconds> created_at;
  std::string cycle;
  std::optional<std::string> execution;
};
struct Artifact {
  std::string identifier;
  std::string name;
  std::string mime;
  std::uint64_t size_bytes = 0;
  std::vector<std::uint8_t> sha256;
  std::optional<std::string> cycle;
  std::optional<std::string> execution;
  std::string caption;
};
/// What a file holds: bytes in memory, or a file on disk, which is sent in parts and never read whole.
using ArtifactContent = std::variant<std::vector<std::uint8_t>, std::filesystem::path>;
/// What an attached file may state, as in `{.caption = "Load Step at 5 A"}`.
struct ArtifactOptions {
  /// Shows beside the file in the app and the report.
  std::string caption{};
  /// Follows from the name's extension when empty.
  std::string mime{};
};
namespace templates {
class Parameter;
} // namespace templates

class File {
public:
  File() = default;
  explicit File(FileValue value) : value_(std::move(value)) {}
  /// A file shipped with the plugin, by its path under `assets/`: a parameter's default.
  static File shipped(std::string asset);
  static File uploaded(std::string name, ::harmos::FileReference reference);
  const std::string &name() const {
    return value_.name();
  }
  std::string digest() const;
  std::filesystem::path path() const;
  const FileValue &value() const {
    return value_;
  }

private:
  friend class templates::Parameter;
  FileValue value_;
  bool asset_ = false;
  bool execution_ = false;
};

struct Scalar {
  struct Exact {
    std::string numerator;
    std::string denominator;
    bool negative = false;
  };
  std::variant<std::monostate, bool, std::int64_t, std::uint64_t, double, std::string, std::vector<std::uint8_t>, Exact,
               std::chrono::sys_time<std::chrono::nanoseconds>, File, std::vector<Scalar>>
      value;
};
/// One field of a form; `value` is what it opened with, `std::monostate` while it is blank.
struct PromptField {
  std::string name;
  std::string label;
  std::string unit;
  Scalar value;
  std::vector<Scalar> choices;
  bool required = false;
};
/// A question with `choices`, or a form with `fields`.
struct PromptQuestion {
  std::string identifier;
  std::string label;
  std::string text;
  std::vector<std::string> choices;
  std::vector<PromptField> fields;
  std::string execution;
};
/// The `choice` taken, the `values` of a form by field name, or `cancelled`. A field left out keeps its value.
struct PromptAnswer {
  std::string choice{};
  std::map<std::string, Scalar> values{};
  bool cancelled = false;
};
/// The replies to the prompts of one run: `named` by a prompt's text or label, as in `{.named = {{"Continue?", {.choice = "Yes"}}}}`,
/// and `otherwise` for every other prompt. A name no prompt asked for is an error once the run ends.
struct Answers {
  std::map<std::string, PromptAnswer> named{};
  std::function<PromptAnswer(const PromptQuestion &)> otherwise{};
};
template <class T> struct RecordRow {
  std::string identifier;
  std::uint64_t sequence = 0;
  std::chrono::sys_time<std::chrono::nanoseconds> timestamp;
  std::chrono::sys_time<std::chrono::nanoseconds> received_at;
  std::string record_type;
  std::uint32_t schema_version = 0;
  std::string source;
  T value;
};
template <class T> struct SampleRow {
  std::string identifier;
  std::uint64_t sequence = 0;
  std::chrono::sys_time<std::chrono::nanoseconds> timestamp;
  std::chrono::sys_time<std::chrono::nanoseconds> received_at;
  std::string stream;
  std::uint32_t schema_version = 0;
  std::string source;
  T value;
  std::map<std::string, Scalar> values;
};
} // namespace dokime

/* === Templates === */

/* === Public Declarations === */

namespace dokime::detail {
google::protobuf::Timestamp timestamp(std::chrono::sys_time<std::chrono::nanoseconds> value);
std::chrono::sys_time<std::chrono::nanoseconds> instant(const google::protobuf::Timestamp &value);
Value encode_scalar(const Scalar &value);
Scalar decode_scalar(const Value &value);
} // namespace dokime::detail
