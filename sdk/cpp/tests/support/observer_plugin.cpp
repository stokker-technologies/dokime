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
#include <optional>
#include <stdexcept>
#include <string>
#include <tuple>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/dokime.hpp"

using dokime::Plugin;
using dokime::documents::Document;
using dokime::documents::field;
using dokime::documents::Section;
using dokime::documents::Summary;
using dokime::documents::TimeSeries;
using dokime::operations::OperationValue;
using dokime::operations::Secret;
using dokime::templates::BinaryObserver;
using dokime::templates::Field;
using dokime::templates::Observer;
using dokime::templates::Pattern;
using dokime::templates::Record;
using dokime::templates::Row;
using dokime::templates::SampleWindow;
using dokime::templates::Source;
using dokime::templates::Stream;
using dokime::templates::Template;
using dokime::templates::TestTemplate;
using dokime::templates::TextObserver;
using std::string;
using std::uint64_t;
using std::vector;
using std::chrono::milliseconds;

/* === Macros === */

/* === Constants === */

const Secret token{"API Token", "token"};
const Secret unlisted{"Other Token", "other"};

/* === Types === */

struct Rail : Stream<Rail> {
  double voltage = 0;
  uint64_t count = 0;
  static Row definition() {
    return {.label = "Output Rail",
            .fields = {Field::of<&Rail::voltage>("Output Voltage", {.unit = "V"}), Field::of<&Rail::count>("Samples Read")}};
  }
};
struct Fan : Stream<Fan> {
  double speed = 0;
  static Row definition() {
    return {.label = "Fan", .fields = {Field::of<&Fan::speed>("Fan Speed", {.unit = "rpm"})}};
  }
};
struct Trip : Record<Trip> {
  string reason;
  static Row definition() {
    return {.label = "Protection Trip", .fields = {Field::of<&Trip::reason>("Reason")}};
  }
};
struct Trace : Stream<Trace> {
  uint64_t size = 0;
  static Row definition() {
    return {.fields = {Field::of<&Trace::size>("Size", {.unit = "B"})}};
  }
};
struct Stray : Record<Stray> {
  bool value = false;
  static Row definition() {
    return {.fields = {Field::of<&Stray::value>("Value")}};
  }
};

/* === Classes === */

// Counts From One in Each Sampling Period, Trips on the Second Sample and Writes an Unlisted Record on the Third.
class RailObserver {
public:
  Rail sample(dokime::operations::Context &context) {
    ++count_;
    if (count_ == 2)
      context.record(Trip{.reason = "Over Current"});
    if (count_ == 3)
      context.record(Stray{});
    return {.voltage = 12.0 + static_cast<double>(count_), .count = count_};
  }

private:
  uint64_t count_ = 0;
};
// Answers Windows in Full Up to Three Samples and Loses One Beyond That.
class FastObserver {
public:
  vector<Rail> sample(dokime::operations::Context &, const SampleWindow &window) {
    vector<Rail> rows;
    for (uint64_t index = 0; index < (window.count > 3 ? window.count - 1 : window.count); ++index)
      rows.push_back({.voltage = static_cast<double>(index), .count = UINT64_MAX});
    return rows;
  }
};
// Fills Two Rails and a Fan From One Read, Which Fails on the Second Sample.
class SupplyObserver {
public:
  std::tuple<Rail, std::optional<Rail>, vector<Fan>> sample(dokime::operations::Context &) {
    ++count_;
    if (count_ == 2)
      throw std::runtime_error("Supply Disconnected");
    const Rail input{.voltage = 24, .count = count_};
    if (count_ == 1)
      return {input, std::nullopt, {{.speed = 900}, {.speed = 910}}};
    return {input, Rail{.voltage = 12, .count = count_}, {}};
  }

private:
  uint64_t count_ = 0;
};
struct DeviceLog : TextObserver<DeviceLog> {
  static Source source() {
    return Source::plugin("/var/log/device", {.include = {"*.log"}});
  }
  static vector<Pattern> patterns() {
    return {{"fault", R"(FAULT (?P<code>\w+)(?: on (?P<unit>\w+))?)"}, {"boot", "^Booting$"}, {"temperature", "Temp (?P<value>.+)"}};
  }
};
struct TraceObserver : BinaryObserver {
  static Source source() {
    return Source::plugin("/var/trace", {.include = {"*.bin"}, .newest = true});
  }
  Trace sample(dokime::operations::Context &, const vector<std::uint8_t> &data) {
    return {.size = data.size()};
  }
};
class SweepTestTemplate : public TestTemplate {
public:
  static Template definition() {
    const auto fast = Rail::named("Fast Rail", "fast");
    const auto voltage = Rail::field(&Rail::voltage);
    const TimeSeries plot{
        .label = "Rail",
        .y = {voltage, fast.field(&Rail::voltage) * 2, voltage.at(Trip::record(), milliseconds(500)), field("other.stream", "value")},
        .markers = {Trip::record()}};
    const Summary summary{.tiles = {{.label = "Last Trip", .value = Trip::field(&Trip::reason).last()}}};
    const Document report{.label = "Sweep Report", .sections = {Section{.label = "Rail", .cards = {plot, summary}}}};
    return Template::from<SweepTestTemplate>(
        {}, {.execution_document = report,
             .cycle_document = report,
             .observers = {Observer::from<RailObserver>({.interval = milliseconds(50), .records = {Trip::record()}}),
                           Observer::from<FastObserver>({.streams = {fast}, .interval = milliseconds(1)}), Observer::from<DeviceLog>(),
                           Observer::from<TraceObserver>(),
                           Observer::from<SupplyObserver>(
                               {.streams = {Rail::named("Input", "input"), Rail::named("Output", "output"), Fan::stream()}})}});
  }
};

/* === Templates === */

/* === Public Functions === */

OperationValue<string, string> read(string identifier, Secret secret) {
  return {.identifier = std::move(identifier), .handler = [secret](dokime::operations::Context &context, string) {
            return context.secret(secret);
          }};
}

/* === Private Functions === */

/* === Entry Point === */

int main() {
  Plugin plugin("bench", "1.0.0",
                {.suites = {{"bench.sweeps", {SweepTestTemplate::definition()}}},
                 .operations = {read("bench.token", token), read("bench.unlisted", unlisted)},
                 .secrets = {token}});
  plugin.serve();
}
