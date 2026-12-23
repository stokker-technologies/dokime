/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "dokime/host/v1/files/follows.pb.h"
#include "dokime/templates/file_observers.hpp"
#include <re2/re2.h>
#include <string_view>

using dokime::host::v1::files::FollowsCloseRequest;
using dokime::host::v1::files::FollowsCloseResponse;
using dokime::host::v1::files::FollowsOpenRequest;
using dokime::host::v1::files::FollowsOpenResponse;
using dokime::host::v1::files::FollowsReadRequest;
using dokime::host::v1::files::FollowsReadResponse;
using harmos::VISIBILITY_PUBLIC;
using harmos::plugin::Operation;
using std::invalid_argument;
using std::lock_guard;
using std::make_shared;
using std::make_unique;
using std::move;
using std::size_t;
using std::string;
using std::string_view;
using std::uint8_t;
using std::vector;

/* === Macros === */

/* === Constants === */

namespace {
// An Unfinished Line Is Handed Over Once It Holds This Many Bytes, So a File Without Newlines Never Stalls.
constexpr size_t LINE_LIMIT = size_t{1} << 20;

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Private Functions === */

// The Text With a Replacement Character for Each Invalid Sequence, as Every SDK Decodes It.
string utf8(string_view bytes) {
  string text;
  text.reserve(bytes.size());
  for (size_t index = 0; index < bytes.size();) {
    const auto at = [&](size_t offset) {
      return index + offset < bytes.size() ? static_cast<uint8_t>(bytes[index + offset]) : uint8_t{0};
    };
    const auto lead = at(0);
    const size_t length = lead < 0x80                    ? 1
                          : lead >= 0xC2 && lead <= 0xDF ? 2
                          : lead >= 0xE0 && lead <= 0xEF ? 3
                          : lead >= 0xF0 && lead <= 0xF4 ? 4
                                                         : 0;
    // The Second Byte's Range Leaves Out Overlong Forms, Surrogates and Values Past the Last Code Point.
    const uint8_t low = lead == 0xE0 ? 0xA0 : lead == 0xF0 ? 0x90 : 0x80;
    const uint8_t high = lead == 0xED ? 0x9F : lead == 0xF4 ? 0x8F : 0xBF;
    size_t valid = 1;
    while (valid < length && at(valid) >= (valid == 1 ? low : 0x80) && at(valid) <= (valid == 1 ? high : 0xBF))
      ++valid;
    if (valid == length)
      text.append(bytes.substr(index, valid));
    else
      text.append("\xEF\xBF\xBD");
    index += valid;
  }
  return text;
}
} // namespace

/* === Public Functions === */

namespace dokime::templates::detail {
struct Patterns::Compiled {
  string name;
  std::unique_ptr<const RE2> expression;
};

Patterns::Patterns(const string &observer, const vector<Pattern> &patterns) {
  auto compiled = make_shared<vector<Compiled>>();
  for (const auto &pattern : patterns) {
    auto expression = make_unique<const RE2>(pattern.expression, RE2::Quiet);
    if (!expression->ok())
      throw invalid_argument("Declare Text Observer " + observer + ": Supply a Valid RE2 Expression for " + pattern.name + ": " +
                             expression->error());
    compiled->push_back({pattern.name, move(expression)});
  }
  compiled_ = move(compiled);
}

vector<LogMatch> Patterns::search(const Line &line) const {
  vector<LogMatch> matches;
  for (const auto &pattern : *compiled_) {
    vector<absl::string_view> groups(static_cast<size_t>(pattern.expression->NumberOfCapturingGroups()) + 1);
    if (!pattern.expression->Match(line.text, 0, line.text.size(), RE2::UNANCHORED, groups.data(), static_cast<int>(groups.size())))
      continue;
    LogMatch match;
    match.pattern = pattern.name;
    match.file = line.path;
    match.line = line.text;
    // A Group That Took No Part Has No Data.
    for (const auto &[index, name] : pattern.expression->CapturingGroupNames())
      if (const auto &group = groups[static_cast<size_t>(index)]; group.data())
        match.groups.emplace(name, string(group));
    matches.push_back(move(match));
  }
  return matches;
}

Follower::~Follower() {
  if (!identifier_)
    return;
  const lock_guard lock(plugin_->follows_gate);
  plugin_->ended_follows.push_back(*identifier_);
}

vector<Follower::Chunk> Follower::read(operations::Context &context, const Source &source) {
  static const Operation<FollowsOpenRequest, FollowsOpenResponse> open("dokime.host.v1.files.Follows/Open", VISIBILITY_PUBLIC);
  static const Operation<FollowsReadRequest, FollowsReadResponse> read("dokime.host.v1.files.Follows/Read", VISIBILITY_PUBLIC);
  static const Operation<FollowsCloseRequest, FollowsCloseResponse> close("dokime.host.v1.files.Follows/Close", VISIBILITY_PUBLIC);
  plugin_ = context.plugin_;
  vector<std::uint64_t> retired;
  {
    const lock_guard lock(plugin_->follows_gate);
    retired.swap(plugin_->ended_follows);
  }
  for (const auto ended : retired) {
    FollowsCloseRequest request;
    request.set_follow_id(ended);
    context.transport_.operation(close, request).get();
  }
  if (!identifier_) {
    FollowsOpenRequest request;
    *request.mutable_source() = source.message();
    identifier_ = context.transport_.operation(open, request).get().follow_id();
  }
  FollowsReadRequest request;
  request.set_follow_id(*identifier_);
  const auto response = context.transport_.operation(read, request).get();
  vector<Chunk> chunks;
  for (const auto &chunk : response.chunks())
    chunks.push_back({chunk.path(), chunk.data(),
                      chunk.has_change() && (chunk.change() == dokime::model::v1::CAPTURE_GAP_REASON_TRUNCATED ||
                                             chunk.change() == dokime::model::v1::CAPTURE_GAP_REASON_REPLACED)});
  return chunks;
}

vector<Line> Follower::lines(operations::Context &context, const Source &source) {
  vector<Line> lines;
  for (const auto &chunk : read(context, source)) {
    auto &partial = partial_[chunk.path];
    if (chunk.restarted)
      partial.clear();
    partial += chunk.data;
    size_t start = 0;
    for (auto end = partial.find('\n'); end != string::npos; end = partial.find('\n', start)) {
      auto text = string_view(partial).substr(start, end - start);
      if (text.ends_with('\r'))
        text.remove_suffix(1);
      lines.push_back({chunk.path, utf8(text)});
      start = end + 1;
    }
    partial.erase(0, start);
    if (partial.size() >= LINE_LIMIT) {
      lines.push_back({chunk.path, utf8(partial)});
      partial.clear();
    }
  }
  return lines;
}

vector<uint8_t> Follower::bytes(operations::Context &context, const Source &source) {
  vector<uint8_t> bytes;
  for (const auto &chunk : read(context, source))
    bytes.insert(bytes.end(), chunk.data.begin(), chunk.data.end());
  return bytes;
}

void follow_one_file(const string &observer, const Source &source) {
  // Newest Keeps One File per Include, So Only a Single Include Narrows to One File.
  const auto &files = source.message();
  if (files.include_size() > 0 && !(files.newest() && files.include_size() == 1))
    throw invalid_argument("Declare Binary Observer " + observer + ": Give It One File, a Path Without include or newest With One include");
}
} // namespace dokime::templates::detail

/* === Entry Point === */
