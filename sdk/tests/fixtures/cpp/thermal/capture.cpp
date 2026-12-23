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
#include <chrono>
#include <cstdint>
#include <cstdlib>
#include <fstream>
#include <optional>
#include <string>
#include <vector>

// Third Party Imports

// Local Imports
#include "capture.hpp"

using dokime::Suite;
using dokime::templates::BinaryObserver;
using dokime::templates::Capture;
using dokime::templates::CaptureResult;
using dokime::templates::Context;
using dokime::templates::Field;
using dokime::templates::LogHits;
using dokime::templates::LogMatch;
using dokime::templates::Observer;
using dokime::templates::Parameter;
using dokime::templates::Pattern;
using dokime::templates::Prompt;
using dokime::templates::Record;
using dokime::templates::Row;
using dokime::templates::Source;
using dokime::templates::Step;
using dokime::templates::Stream;
using dokime::templates::Template;
using dokime::templates::TestTemplate;
using dokime::templates::TextObserver;
using std::ios;
using std::ofstream;
using std::optional;
using std::string;
using std::uint64_t;
using std::vector;
using std::chrono::hours;
using std::chrono::milliseconds;

/* === Constants === */

constexpr milliseconds poll_interval{20};

/* === Types === */

namespace {
struct Device {
  string root;
  string reports;
  static vector<Parameter> definition() {
    return {Parameter::of<&Device::root>("Root Folder"),
            Parameter::of<&Device::reports>("Reports Folder")};
  }
};
struct Captured : Record<Captured> {
  std::uint32_t files = 0;
  uint64_t bytes = 0;
  std::uint32_t gaps = 0;
  static Row definition() {
    return {.fields = {Field::of<&Captured::files>("Files"),
                       Field::of<&Captured::bytes>("Bytes", {.unit = "B"}),
                       Field::of<&Captured::gaps>("Gaps")},
            .package = "capture"};
  }
};
// What the Operator Finds at the Charger.
struct Inspection {
  string note;
  optional<double> supply{};
  bool passed = false;
  static Prompt definition() {
    return {.label = "Charger Inspection",
            .fields = {Parameter::of<&Inspection::note>("Note"),
                       Parameter::of<&Inspection::supply>(
                           "Supply Voltage",
                           {.unit = "V", .min = 0, .required = true}),
                       Parameter::of<&Inspection::passed>("Passed")}};
  }
};
struct Inspected : Record<Inspected> {
  string note;
  optional<double> supply{};
  bool passed = false;
  static Row definition() {
    return {.fields = {Field::of<&Inspected::note>("Note"),
                       Field::of<&Inspected::supply>("Supply Voltage",
                                                     {.unit = "V"}),
                       Field::of<&Inspected::passed>("Passed")},
            .package = "capture"};
  }
};
struct Trace : Stream<Trace> {
  std::int64_t bytes = 0;
  static Row definition() {
    return {.fields = {Field::of<&Trace::bytes>("New Bytes", {.unit = "B"})},
            .package = "capture"};
  }
};

string device() {
  const auto *root = std::getenv("DOKIME_CAPTURE_DEVICE");
  return root ? root : "/";
}
void append(const string &path, const string &data) {
  ofstream(path, ios::binary | ios::app) << data;
}
void record(Context &ctx, const CaptureResult &result) {
  Captured written{.files = static_cast<std::uint32_t>(result.artifacts.size()),
                   .gaps = static_cast<std::uint32_t>(result.gaps.size())};
  for (const auto &artifact : result.artifacts)
    written.bytes += artifact.size_bytes();
  ctx.record(written);
}

/* === Classes === */

struct DeviceLogObserver : TextObserver<DeviceLogObserver> {
  static Source source() {
    return Source::plugin(device(), {.include = {"device.log"}});
  }
  static vector<Pattern> patterns() {
    return {{"error", R"(ERROR (?P<code>\d+)(?: (?P<detail>\w+))?)"}};
  }
};
// Counts the Bytes the Device Trace Gained.
struct TraceObserver : BinaryObserver {
  static Source source() {
    return Source::plugin(device() + "/nested/trace.bin");
  }
  Trace sample(dokime::operations::Context &,
               const vector<std::uint8_t> &data) {
    return {.bytes = static_cast<std::int64_t>(data.size())};
  }
};
class CopyTestTemplate : public TestTemplate {
public:
  Device parameters;

  void copy(Context &ctx) {
    record(ctx, ctx.copy(Source::plugin(parameters.root, {.include = {"**"}}),
                         "device"));
  }
  static Template definition() {
    return Template::from<CopyTestTemplate>(
        {}, {.steps = {Step::method<&CopyTestTemplate::copy>("Copy")},
             .records = {Captured::record()}});
  }
};
class WindowTestTemplate : public TestTemplate {
public:
  Device parameters;

  void start(Context &ctx) {
    capture_ =
        ctx.stream(Source::plugin(parameters.root, {.include = {"*.log"}}),
                   "window", {.interval_setting = "capture_interval"});
  }
  void produce(Context &) {
    // The Device Appends to Its Existing Log and Creates a New One Inside the
    // Window.
    append(parameters.root + "/device.log", "late\n");
    append(parameters.root + "/fresh.log", "fresh\n");
  }
  void stop(Context &ctx) { record(ctx, capture_->stop(ctx)); }
  static Template definition() {
    return Template::from<WindowTestTemplate>(
        {}, {.steps = {Step::method<&WindowTestTemplate::start>("Start"),
                       Step::method<&WindowTestTemplate::produce>("Produce"),
                       Step::method<&WindowTestTemplate::stop>("Stop")},
             .records = {Captured::record()}});
  }

private:
  optional<Capture> capture_;
};
class MirrorTestTemplate : public TestTemplate {
public:
  Device parameters;

  void start(Context &ctx) {
    // Only the Initial Pass and the Final Pass at Stop Run Within the Hour.
    capture_ =
        ctx.mirror(Source::plugin(parameters.reports,
                                  {.include = {"*.txt"}, .newest = true}),
                   "mirror", {.interval = hours(1)});
  }
  void rewrite(Context &) {
    ofstream(parameters.reports + "/b.txt", ios::binary) << "b22\n";
  }
  void stop(Context &ctx) { record(ctx, capture_->stop(ctx)); }
  static Template definition() {
    return Template::from<MirrorTestTemplate>(
        {}, {.steps = {Step::method<&MirrorTestTemplate::start>("Start"),
                       Step::method<&MirrorTestTemplate::rewrite>("Rewrite"),
                       Step::method<&MirrorTestTemplate::stop>("Stop")},
             .records = {Captured::record()}});
  }

private:
  optional<Capture> capture_;
};
class WatchTestTemplate : public TestTemplate {
public:
  Device parameters;

  void watch(Context &ctx) {
    // Each Observer's Follow Starts at Its File's End on Its First Sample, So
    // the Device Writes Only After One.
    while (ctx.samples<LogHits>(DeviceLogObserver::stream()).count() == 0 ||
           ctx.samples<Trace>().count() == 0)
      ctx.sleep(poll_interval);
    append(parameters.root + "/device.log", "ERROR 42\nINFO ready\n");
    append(parameters.root + "/nested/trace.bin", "\3\4\5\6");
    while (ctx.records<LogMatch>(DeviceLogObserver::matches()).count() == 0 ||
           ctx.statistics(Trace::field(&Trace::bytes)).sum() < 4)
      ctx.sleep(poll_interval);
  }
  static Template definition() {
    return Template::from<WatchTestTemplate>(
        {}, {.steps = {Step::method<&WatchTestTemplate::watch>("Watch")},
             .observers = {
                 Observer::from<DeviceLogObserver>({.interval = poll_interval}),
                 Observer::from<TraceObserver>({.interval = poll_interval})}});
  }
};
class InspectTestTemplate : public TestTemplate {
public:
  Device parameters;

  void inspect(Context &ctx) {
    const auto found =
        ctx.prompt(Inspection{.note = "Cable 2"}, "Look at the Indicator");
    ctx.note(found.note + " Inspected");
    ctx.artifact("scope/burst.txt",
                 vector<std::uint8_t>{'b', 'u', 'r', 's', 't', '\n'},
                 {.caption = "Load Step at 5 A"});
    Inspected written;
    written.note = found.note;
    written.supply = found.supply;
    written.passed = found.passed;
    ctx.record(written);
  }
  static Template definition() {
    return Template::from<InspectTestTemplate>(
        {}, {.steps = {Step::method<&InspectTestTemplate::inspect>("Inspect")},
             .records = {Inspected::record()}});
  }
};
} // namespace

/* === Public Functions === */

Suite capture_suite() {
  return {"thermal.capture",
          {CopyTestTemplate::definition(), WindowTestTemplate::definition(),
           MirrorTestTemplate::definition(), WatchTestTemplate::definition(),
           InspectTestTemplate::definition()},
          "Capture"};
}
