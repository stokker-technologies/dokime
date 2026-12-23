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
#include <chrono>
#include <cstdint>
#include <exception>
#include <iostream>
#include <optional>
#include <string>
#include <utility>
#include <vector>

// Third Party Imports
#include <google/protobuf/wrappers.pb.h>
#include <grpc/event_engine/event_engine.h>

// Local Imports
#include "capture.hpp"
#include "dokime/dokime.hpp"

using dokime::Plugin;
using dokime::PluginSettings;
using dokime::operations::OperationPolicy;
using dokime::operations::OperationValue;
using dokime::operations::RetryPolicy;
using dokime::operations::Settings;
using dokime::templates::Case;
using dokime::templates::Check;
using dokime::templates::Context;
using dokime::templates::Criterion;
using dokime::templates::Field;
using dokime::templates::Observer;
using dokime::templates::Parameter;
using dokime::templates::Record;
using dokime::templates::Row;
using dokime::templates::SampleWindow;
using dokime::templates::Step;
using dokime::templates::Stream;
using dokime::templates::StreamSource;
using dokime::templates::StreamType;
using dokime::templates::Template;
using dokime::templates::TestTemplate;
using google::protobuf::BytesValue;
using grpc_event_engine::experimental::ShutdownDefaultEventEngine;
using std::cerr;
using std::exception;
using std::move;
using std::optional;
using std::string;
using std::to_string;
using std::uint64_t;
using std::vector;
using std::chrono::duration;
using std::chrono::milliseconds;
using std::chrono::seconds;

/* === Constants === */

/* === Types === */

struct Temperature : Stream<Temperature> {
  double celsius = 0;
  static Row definition() {
    return {.fields = {Field::of<&Temperature::celsius>("Temperature", {.unit = "°C"})}, .package = "thermal"};
  }
};
struct Counter : Stream<Counter> {
  uint64_t value = 0;
  static Row definition() {
    return {.label = "Exact Counter", .fields = {Field::of<&Counter::value>("Count")}, .package = "thermal"};
  }
};
// What the Chamber Controller Logged While It Ramped, Read Back at Once.
struct RampProfile : Stream<RampProfile> {
  double setpoint = 0;
  optional<bool> heater{};
  static Row definition() {
    return {.fields = {Field::of<&RampProfile::setpoint>("Setpoint", {.unit = "°C"}), Field::of<&RampProfile::heater>("Heater On")},
            .package = "thermal"};
  }
};
struct Door : Record<Door> {
  bool closed = false;
  static Row definition() {
    return {.label = "Door Check", .fields = {Field::of<&Door::closed>("Closed")}, .package = "thermal"};
  }
};
struct CycleParameters {
  double limit = 85.0;
  static vector<Parameter> definition() {
    return {Parameter::of<&CycleParameters::limit>("Temperature Limit", {.unit = "°C"})};
  }
};
struct LoadParameters {
  bool burst = false;
  static vector<Parameter> definition() {
    return {Parameter::of<&LoadParameters::burst>("Single Stream")};
  }
};

/* === Classes === */

class ThermalSettings : public Settings {
public:
  using Settings::Settings;
  const duration<double> load_interval = setting("Load Interval", "load_interval", duration<double>(0.001));
  const duration<double> capture_interval = setting("Capture Interval", "capture_interval", duration<double>(0.05));
};
// Approaches the Chamber Target on Each Granted Sample.
class TemperatureObserver {
public:
  Temperature sample(dokime::operations::Context &) {
    celsius_ += (84.0 - celsius_) * 0.25;
    return {.celsius = celsius_};
  }

private:
  double celsius_ = 23.0;
};
// A 1 kHz Stream Answers Each Host Window at Once.
class CounterObserver {
public:
  vector<Counter> sample(dokime::operations::Context &, const SampleWindow &window) {
    return vector<Counter>(window.count, Counter{.value = 1152921504606847975ULL});
  }
};
class CycleTestTemplate : public TestTemplate {
public:
  CycleParameters parameters;

  void initialize(Context &ctx) {
    ctx.log("Initialized");
  }
  void ramp(Context &ctx) {
    const vector<RampProfile> logged{{.setpoint = 25.0, .heater = true}, {.setpoint = 60.0, .heater = true}, {.setpoint = 84.0}};
    ctx.sample(logged, {.interval = seconds(1)});
    ctx.progress(1, 2, "Ramp to Target");
  }
  void hold(Context &ctx) {
    const auto answer = ctx.prompt("Is the Door Closed?", {"Yes", "No"});
    ctx.record(Door{.closed = answer == "Yes"});
    ctx.sleep(milliseconds(2500));
    ctx.progress(2, 2, "Hold");
  }
  vector<Check> within_limit(Context &ctx) {
    // The Host Settles Every Stream Before Criteria, While a Step's Last Samples May Still Be on Their Way When It Ends.
    const auto statistics = ctx.statistics(Temperature::field(&Temperature::celsius));
    const auto door = ctx.records<Door, &CycleTestTemplate::hold>().last();
    if (ctx.samples<RampProfile>().count() != 3)
      throw std::runtime_error("Read the Ramp Profile: Expected Three Samples");
    return {{.label = "Peak Temperature", .value = statistics.max, .max = parameters.limit, .unit = "°C"},
            {.label = "Door Closed", .value = door.closed, .equals = true}};
  }
  void cleanup(Context &ctx) {
    ctx.log("Cleaned Up");
  }
  static Template definition() {
    const OperationPolicy retried{.retries = RetryPolicy{.total_attempts = 3, .initial = milliseconds(100)}};
    return Template::from<CycleTestTemplate>(
        "Thermal Cycle",
        {.steps = {Step::method<&CycleTestTemplate::ramp>("Ramp to Target", {.policy = retried, .replay_safe = true}),
                   Step::method<&CycleTestTemplate::hold>("Hold", {.repeatable = true})},
         .criteria = {Criterion::method<&CycleTestTemplate::within_limit>("Temperature Within Limit")},
         .observers = {Observer::from<TemperatureObserver>(), Observer::from<CounterObserver>({.interval = milliseconds(1)})},
         .records = {Door::record()},
         .streams = {RampProfile::stream()}});
  }
};
// Captures 128 Counters at Once, or the One Whose Interval a Benchmark Lowers.
class LoadTestTemplate : public TestTemplate {
public:
  LoadParameters parameters;

  Case materialize() {
    if (parameters.burst)
      return {.streams = {{burst()}}};
    vector<StreamSource> channels;
    for (int index = 0; index < 128; ++index)
      channels.push_back(channel(index));
    return {.streams = move(channels)};
  }
  void initialize(Context &ctx) {
    ctx.progress(0, 1, "Hold");
  }
  void hold(Context &ctx) {
    ctx.cancelled();
  }
  static Template definition() {
    vector<Observer> observers;
    for (int index = 0; index < 128; ++index)
      observers.push_back(Observer::from<CounterObserver>({.streams = {channel(index)}, .interval = milliseconds(1)}));
    observers.push_back(
        Observer::from<CounterObserver>({.streams = {burst()}, .interval = milliseconds(1), .interval_setting = "load_interval"}));
    return Template::from<LoadTestTemplate>("Thermal Load",
                                            {.steps = {Step::method<&LoadTestTemplate::hold>("Hold")}, .observers = move(observers)});
  }

private:
  static StreamType<Counter> burst() {
    return Counter::named("Single-Stream Ceiling", "burst");
  }
  static StreamType<Counter> channel(int index) {
    const auto number = to_string(1000 + index).substr(1);
    return Counter::named("Channel " + number, "channel_" + number);
  }
};

/* === Entry Point === */

int main() {
  int result = 0;
  try {
    const OperationValue<BytesValue, BytesValue> echo{.identifier = "thermal.echo",
                                                      .handler = [](dokime::operations::Context &, BytesValue request) {
                                                        return request;
                                                      }};
    Plugin plugin(
        "thermal", "1.0.0",
        {.suites = {{"thermal.thermal", {CycleTestTemplate::definition(), LoadTestTemplate::definition()}, "Thermal"}, capture_suite()},
         .operations = {echo},
         .settings = {PluginSettings::of<ThermalSettings>()}});
    plugin.serve();
  } catch (const exception &error) {
    cerr << error.what() << '\n';
    result = 1;
  }
  ShutdownDefaultEventEngine();
  return result;
}
