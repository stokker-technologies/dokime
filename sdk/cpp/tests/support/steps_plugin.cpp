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
#include <optional>
#include <stdexcept>
#include <string>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/plugin.hpp"

using dokime::Plugin;
using dokime::templates::Capture;
using dokime::templates::Case;
using dokime::templates::Check;
using dokime::templates::Context;
using dokime::templates::Criterion;
using dokime::templates::Field;
using dokime::templates::Parameter;
using dokime::templates::Prompt;
using dokime::templates::Record;
using dokime::templates::Row;
using dokime::templates::Source;
using dokime::templates::Step;
using dokime::templates::Stream;
using dokime::templates::Template;
using dokime::templates::TestTemplate;
using std::string;
using std::vector;

/* === Macros === */

/* === Constants === */

/* === Types === */

struct Reading : Record<Reading> {
  std::int64_t channel = 0;
  static Row definition() {
    return {.fields = {Field::of<&Reading::channel>("Channel")}};
  }
};
struct Waveform : Stream<Waveform> {
  double voltage = 0;
  std::optional<bool> clipped{};
  static Row definition() {
    return {.fields = {Field::of<&Waveform::voltage>("Voltage", {.unit = "V"}), Field::of<&Waveform::clipped>("Clipped")}};
  }
};
struct Meter : Stream<Meter> {
  std::optional<std::uint64_t> energy{};
  static Row definition() {
    return {.fields = {Field::of<&Meter::energy>("Energy")}};
  }
};
struct Inspection {
  string note;
  std::optional<double> supply{};
  bool passed = false;
  static Prompt definition() {
    return {.label = "Charger Inspection",
            .fields = {Parameter::of<&Inspection::note>("Note"),
                       Parameter::of<&Inspection::supply>("Supply Voltage", {.unit = "V", .required = true}),
                       Parameter::of<&Inspection::passed>("Passed")}};
  }
};
struct ChannelsParameters {
  string choice = "channels";
  static vector<Parameter> definition() {
    return {Parameter::of<&ChannelsParameters::choice>("Choice")};
  }
};

/* === Classes === */

class ChannelsTestTemplate : public TestTemplate {
public:
  ChannelsParameters parameters;

  Case materialize() {
    if (parameters.choice == "undeclared")
      return {.steps = {{Step::method<&ChannelsTestTemplate::other>("Other")}}};
    if (parameters.choice == "missing")
      return {.steps = {{Step::method<&ChannelsTestTemplate::measure>("Measure")}}};
    if (parameters.choice == "inspection")
      return {.steps = {{Step::method<&ChannelsTestTemplate::inspect>("Inspect")}}};
    if (parameters.choice == "capture")
      return {.steps = {{Step::method<&ChannelsTestTemplate::start>("Start"), Step::method<&ChannelsTestTemplate::finish>("Finish")}}};
    if (parameters.choice == "repeated")
      return {.steps = {{channel(2), channel(2)}}};
    return {.steps = {{channel(2), channel(4)}}};
  }
  void measure(Context &context, std::int64_t channel) {
    context.record(Reading{.channel = channel});
    context.sample(vector<Waveform>{});
    vector<Waveform> waveform(200000);
    for (std::size_t index = 0; index < waveform.size(); ++index) {
      waveform[index].voltage = static_cast<double>(index);
      if (index % 2 == 0)
        waveform[index].clipped = false;
    }
    context.sample(waveform, {.interval = std::chrono::microseconds(1)});
  }
  void inspect(Context &context) {
    const auto inspection = context.prompt(Inspection{.note = "Steady"}, "Look at the Indicator");
    if (inspection.note != "Steady" || inspection.supply != 12.5 || !inspection.passed)
      throw std::runtime_error("Read Inspection: Expected the Submitted Values");
  }
  void start(Context &context) {
    context.copy(Source::plugin("/etc/device/config.toml"), "config.toml");
    logs_ = context.stream(Source::host("/var/log/device", {.include = {"*.log"}, .exclude = {"old.log"}}), "logs");
    context.mirror(Source::plugin("/var/log/device", {.include = {"*.log"}, .newest = true}), "latest",
                   {.interval_setting = "poll_interval"});
  }
  void finish(Context &context) {
    const auto held = logs_->stop(context);
    const auto note = context.note(std::to_string(held.artifacts.at(0).size_bytes()) + " B, a Gap After " +
                                   std::to_string(held.gaps.at(0).offset()) + " B");
    if (note.execution != "run")
      throw std::runtime_error("Write Note: Expected It on This Execution");
  }
  void other(Context &) {}
  vector<Check> read_back(Context &context) {
    refused(
        [&] {
          context.records<Reading, &ChannelsTestTemplate::measure>();
        },
        "Select Step measure: Several Steps Run It, So Name One by Its Identifier: channel_2, channel_4");
    refused(
        [&] {
          context.records<Reading>("channel_3");
        },
        "Select Step channel_3: Name a Step This Case Runs: channel_2, channel_4");
    // Only the Bare Field Has Statistics, and They Have Its Type; an Empty One Is Refused, Though It Counts.
    refused(
        [&] {
          context.statistics(Meter::field(&Meter::energy), "channel_2");
        },
        "Read Statistics: meter.energy Has No Values in Step channels.sweep.channels.channel_2; Ask samples().count() First Whether "
        "There Are Any");
    const auto energy = context.statistics(Meter::field(&Meter::energy));
    static_assert(std::is_same_v<decltype(energy.max), std::uint64_t> && std::is_same_v<decltype(energy.sum()), std::uint64_t>);
    refused(
        [&] {
          energy.sum();
        },
        "Read Statistics: The Number Does Not Fit Its Type");
    return {{.label = "Samples", .value = context.samples<Meter>().count(), .equals = 2},
            {.label = "Highest Energy", .value = energy.max, .min = energy.min, .max = UINT64_MAX, .unit = "J"},
            {.label = "Mean Energy", .value = energy.mean, .min = 3.5F},
            {.label = "Last Channel", .value = std::to_string(context.records<Reading>("channel_4").last().channel), .equals = "4"}};
  }
  static Template definition() {
    return Template::from<ChannelsTestTemplate>(
        {}, {.steps = {Step::method<&ChannelsTestTemplate::measure>("Measure"), Step::method<&ChannelsTestTemplate::inspect>("Inspect"),
                       Step::method<&ChannelsTestTemplate::start>("Start"), Step::method<&ChannelsTestTemplate::finish>("Finish")},
             .criteria = {Criterion::method<&ChannelsTestTemplate::read_back>("Read Back")},
             .records = {Reading::record()},
             .streams = {Waveform::stream(), Meter::stream()}});
  }

private:
  std::optional<Capture> logs_;
  static Step channel(std::int64_t number) {
    return Step::method<&ChannelsTestTemplate::measure>("Channel " + std::to_string(number),
                                                        {.identifier = "channel_" + std::to_string(number), .arguments = {number}});
  }
  template <class F> static void refused(F read, const string &expected) {
    try {
      read();
    } catch (const std::exception &error) {
      if (error.what() == expected)
        return;
      throw;
    }
    throw std::runtime_error("Read Step: Expected a Refusal");
  }
};

/* === Templates === */

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */

int main() {
  Plugin plugin("channels", "1.0.0", {.suites = {{"channels.sweep", {ChannelsTestTemplate::definition()}, "Sweep"}}});
  plugin.serve();
}
