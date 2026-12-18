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
#include <exception>
#include <iostream>
#include <utility>

// Third Party Imports
#include <grpc/event_engine/event_engine.h>

// Local Imports
#include "dokime/dokime.hpp"
#include "thermal.pb.h"

using dokime::Plugin;
using dokime::authoring::Number;
using dokime::operations::OperationPolicy;
using dokime::operations::RetryPolicy;
using dokime::templates::Context;
using dokime::templates::Criterion;
using dokime::templates::Observer;
using dokime::templates::Record;
using dokime::templates::Step;
using dokime::templates::Stream;
using dokime::templates::Template;
using dokime::templates::TestTemplate;
using dokime::templates::WindowObserver;
using dokime::templates::sampling::Window;
using google::protobuf::Duration;
using grpc_event_engine::experimental::ShutdownDefaultEventEngine;
using std::cerr;
using std::exception;
using std::move;
using std::uint64_t;
using std::chrono::milliseconds;
using thermal::v1::Counter;
using thermal::v1::CounterColumns;
using thermal::v1::Door;
using thermal::v1::Temperature;

/* === Classes === */

class ThermalTestTemplate : public TestTemplate {
public:
  inline static const Record<Door> door{"door", "Door Check"};
  inline static const Stream<Temperature> temperature_stream{"temperature", "Temperature [°C]"};
  inline static const Stream<Counter> counter_stream{"counter", "Exact Counter"};

  void initialize(Context &ctx) {
    limit_ = ctx.parameters().at("limit").number();
    ctx.log("Initialized");
  }
  void ramp(Context &ctx) {
    ctx.progress(1, 2, "Ramp to Target");
  }
  void hold(Context &ctx) {
    const auto answer = ctx.prompt("Is the Door Closed?", {"Yes", "No"});
    Door reading;
    reading.set_closed(answer == "Yes");
    ctx.record(door, reading);
    ctx.sleep(milliseconds(2500));
    ctx.progress(2, 2, "Hold");
  }
  bool within_limit(Context &ctx) {
    const auto statistics = ctx.statistics<&ThermalTestTemplate::hold>(temperature_stream, "celsius");
    const auto reading = ctx.records<&ThermalTestTemplate::hold>(door).last();
    const bool has_samples = statistics.count() > 0 && statistics.has_max() && statistics.max().has_number();
    return has_samples && statistics.max().number() <= limit_ && reading.closed();
  }
  void cleanup(Context &ctx) {
    ctx.log("Cleaned Up");
  }
  Temperature sample_temperature(Context &) {
    // Approach the Chamber Target on Each Granted Sample.
    celsius_ += (84.0 - celsius_) * 0.25;
    Temperature sample;
    sample.set_celsius(celsius_);
    return sample;
  }
  CounterColumns sample_counter(Context &, const Window &window) {
    CounterColumns columns;
    for (uint64_t index = 0; index < window.count; ++index)
      columns.add_value(1152921504606847975ULL);
    return columns;
  }
  static Template definition() {
    const OperationPolicy retried{.retries = RetryPolicy{.total_attempts = 3, .initial = milliseconds(100)}};
    auto ramp_step =
        Step::method<&ThermalTestTemplate::ramp>("Ramp to Target", {.identifier = "ramp", .policy = retried, .replay_safe = true});
    auto hold_step = Step::method<&ThermalTestTemplate::hold>("Hold", {.identifier = "hold"});
    auto limit_check = Criterion::method<&ThermalTestTemplate::within_limit>("Temperature Within Limit", {.identifier = "within_limit"});
    Duration second;
    second.set_seconds(1);
    auto temperature_observer = Observer<Temperature>::method<&ThermalTestTemplate::sample_temperature>(temperature_stream, second);
    // A 1 kHz Stream Answers Each Host Window at Once.
    Duration millisecond;
    millisecond.set_nanos(1000000);
    auto counter_observer =
        WindowObserver<Counter, CounterColumns>::method<&ThermalTestTemplate::sample_counter>(counter_stream, millisecond);
    return Template::from<ThermalTestTemplate>("Thermal Cycle",
                                               {.identifier = "cycle",
                                                .parameters = {Number{.id = "limit", .label = "Limit", .default_value = 85}},
                                                .steps = {ramp_step, hold_step},
                                                .criteria = {limit_check},
                                                .streams = {temperature_observer, counter_observer}});
  }

private:
  double limit_ = 0;
  double celsius_ = 23.0;
};

/* === Entry Point === */

int main() {
  int result = 0;
  try {
    auto value = ThermalTestTemplate::definition();
    Plugin plugin("thermal", "1.0.0", {.suites = {{"thermal.thermal", {move(value)}, "Thermal"}}, .records = {ThermalTestTemplate::door}});
    plugin.serve();
  } catch (const exception &error) {
    cerr << error.what() << '\n';
    result = 1;
  }
  ShutdownDefaultEventEngine();
  return result;
}
