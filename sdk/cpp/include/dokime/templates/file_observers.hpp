/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

/* === Imports === */

#include "dokime/operations.hpp"
#include "dokime/rows.hpp"
#include "dokime/templates/captures.hpp"
#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <vector>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::templates {
/// One complete line a followed file gained, without its line ending.
struct Line {
  std::string path;
  std::string text;
};

/// What a text observer samples: how many pattern hits the new lines held.
struct LogHits : Stream<LogHits> {
  std::int64_t hits = 0;
  static Row definition() {
    return {.fields = {Field::of<&LogHits::hits>("Matches")}, .package = "dokime.sdk"};
  }
};

/// One pattern hit: the pattern's name, the file and line it matched, and the named groups that took part.
struct LogMatch : Record<LogMatch> {
  std::string pattern;
  std::string file;
  std::string line;
  std::map<std::string, std::string> groups;
  static Row definition() {
    return {.fields = {Field::of<&LogMatch::pattern>("Pattern"), Field::of<&LogMatch::file>("File"), Field::of<&LogMatch::line>("Line"),
                       Field::of<&LogMatch::groups>("Groups")},
            .package = "dokime.sdk"};
  }
};

/// A regular expression a text observer searches in every line, as in `{"error", R"(ERROR (?P<code>\d+))"}`.
///
/// RE2 compiles it, which has no lookaround and no backreferences. The plugin refuses to load with one that does not compile.
struct Pattern {
  std::string name;
  std::string expression;
};

namespace detail {
class Patterns {
public:
  Patterns(const std::string &observer, const std::vector<Pattern> &patterns);
  std::vector<LogMatch> search(const Line &line) const;

private:
  struct Compiled;
  std::shared_ptr<const std::vector<Compiled>> compiled_;
};
// A Host Follow Opened on the First Sample; an Observer Cannot Reach the Host as Its Period Ends, So the Plugin's Next Follower
// Sample Closes It.
class Follower {
public:
  Follower() = default;
  Follower(const Follower &) = delete;
  Follower &operator=(const Follower &) = delete;

protected:
  ~Follower();

private:
  friend struct Following;
  struct Chunk {
    std::string path;
    std::string data;
    bool restarted = false;
  };
  std::vector<Chunk> read(operations::Context &context, const Source &source);
  // Complete Lines of Each File; a Truncated or Replaced File Drops Its Partial Line.
  std::vector<Line> lines(operations::Context &context, const Source &source);
  std::vector<std::uint8_t> bytes(operations::Context &context, const Source &source);
  std::optional<std::uint64_t> identifier_;
  std::shared_ptr<dokime::detail::PluginState> plugin_;
  std::map<std::string, std::string> partial_;
};
void follow_one_file(const std::string &observer, const Source &source);
} // namespace detail

/// Follows source files and searches every complete line they gain.
///
///     struct DeviceLog : TextObserver<DeviceLog> {
///       static Source source() {
///         return Source::plugin("/var/log/device", {.include = {"*.log"}});
///       }
///       static std::vector<Pattern> patterns() {
///         return {{"error", R"(ERROR (?P<code>\d+))"}};
///       }
///     };
///     const auto log = Observer::from<DeviceLog>();
///
/// Each hit of a pattern becomes one record of `DeviceLog::matches()`, and each sample counts the hits. Lines decode as UTF-8. The struct
/// names its stream; a static `label()` or `identifier()` states another one. To handle the lines another way, write
/// `LogHits sample(operations::Context &, const std::vector<Line> &)`.
template <class T> class TextObserver : public detail::Follower {
public:
  static std::string label() {
    return build_label(detail::type_name<T>());
  }
  static std::string identifier() {
    return build_identifier(detail::type_name<T>());
  }
  static std::vector<Pattern> patterns() {
    return {};
  }
  /// The hits it samples, as in `DeviceLog::stream().field(&LogHits::hits)`.
  static StreamType<LogHits> stream() {
    return LogHits::named(T::label(), T::identifier());
  }
  /// The matches it writes, as in `context.records<LogMatch>(DeviceLog::matches())`.
  static RecordType<LogMatch> matches() {
    return LogMatch::named(T::label() + " Match", T::identifier() + ".match");
  }
  LogHits sample(operations::Context &context, const std::vector<Line> &lines) {
    LogHits result;
    for (const auto &line : lines)
      for (const auto &match : compiled().search(line)) {
        context.record(match, matches());
        ++result.hits;
      }
    return result;
  }

private:
  friend class Observer;
  static const detail::Patterns &compiled() {
    static const detail::Patterns value(T::identifier(), T::patterns());
    return value;
  }
};

/// Follows one source file and samples the bytes it gained.
///
///     struct TraceObserver : BinaryObserver {
///       static Source source() {
///         return Source::plugin("/var/trace/device.bin");
///       }
///       Trace sample(operations::Context &, const std::vector<std::uint8_t> &data);
///     };
///
/// The source is one file: a path without `include`, or `newest` with one include.
class BinaryObserver : public detail::Follower {};

namespace detail {
template <class O>
concept FollowsText = std::derived_from<O, TextObserver<O>>;
template <class O>
concept FollowsBytes = std::derived_from<O, BinaryObserver>;
struct Following {
  template <class O> static auto sample(O &observer, operations::Context &context) {
    Follower &follower = observer;
    if constexpr (FollowsText<O>)
      return observer.sample(context, follower.lines(context, O::source()));
    else
      return observer.sample(context, follower.bytes(context, O::source()));
  }
};
} // namespace detail
} // namespace dokime::templates

/* === Templates === */

/* === Public Declarations === */
