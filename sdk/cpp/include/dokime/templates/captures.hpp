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
#include <chrono>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Declarations === */

namespace dokime::templates {
class Context;

/// Which files under a path a source selects; without `include` the path is one file.
struct FileSelection {
  std::vector<std::string> include{};
  /// Files skipped even when an include selects them.
  std::vector<std::string> exclude{};
  /// Keeps only the newest file of each include.
  bool newest = false;
};

/// Files a capture or a followed file reads, as in `Source::plugin("/var/log/device", {.include = {"*.log"}})`.
class Source {
public:
  /// An absolute path on the plugin's machine.
  static Source plugin(const std::string &path, const FileSelection &files = {});
  /// An absolute path on the host's machine.
  static Source host(const std::string &path, const FileSelection &files = {});
  /// An `ftp://` or `ftps://` URL with the user name in it, reached from the host with a secret the plugin lists.
  static Source ftp(const std::string &url, const FileSelection &files = {}, const std::optional<operations::Secret> &secret = {});
  /// An absolute path on `user@host` or `user@host:port`, reached from a host built with SSH support.
  static Source ssh(const std::string &host, const std::string &path, const FileSelection &files = {},
                    const std::optional<operations::Secret> &secret = {});
  const harmos::Source &message() const {
    return message_;
  }

private:
  Source(harmos::Source message, const FileSelection &files, const std::optional<operations::Secret> &secret);
  harmos::Source message_;
};

/// How often a stream or mirror passes over its source.
struct CaptureOptions {
  std::chrono::duration<double> interval{1};
  /// A plugin duration setting that replaces `interval`.
  std::string interval_setting{};
};

/// The artifacts a capture wrote, and the gaps where it missed bytes of a file.
struct CaptureResult {
  std::vector<CapturedArtifact> artifacts;
  std::vector<CaptureGap> gaps;
};

/// A running stream or mirror. Any later handler of the execution stops it; otherwise the execution's end does.
class Capture {
public:
  /// Takes a final pass and stops, as in `capture.stop(context)`.
  CaptureResult stop(Context &context) const;

private:
  friend class Context;
  explicit Capture(std::uint64_t identifier) : identifier_(identifier) {}
  std::uint64_t identifier_;
};
} // namespace dokime::templates
