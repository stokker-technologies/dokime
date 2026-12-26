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
#include <stdexcept>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/plugin.hpp"

using dokime::Plugin;
using dokime::PluginResource;
using dokime::PluginSettings;
using dokime::Suite;
using dokime::Value;
using dokime::operations::OperationValue;
using dokime::operations::TraceabilityEntry;
using dokime::templates::Template;
using dokime::templates::TestTemplate;
using std::runtime_error;
using std::shared_ptr;
using std::string;
using std::vector;
using std::chrono::duration;
using std::chrono::seconds;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

class ConnectionSettings : public dokime::operations::Settings {
public:
  using Settings::Settings;
  const string api_address = setting<string>("Remote API Address", "api_address", "127.0.0.1:30059");
  const duration<double> dll_timeout =
      setting("DLL Host Timeout", "dll_timeout", duration<double>(5), {.minimum = seconds(0), .maximum = seconds(30)});
};
class Transport : public dokime::operations::Resource {
public:
  bool closed = false;
  void close() override {
    closed = true;
  }
};
class RemoteApi : public dokime::operations::Resource {
public:
  string address;
  unsigned closes = 0;
  shared_ptr<Transport> transport;
  void open(dokime::operations::Context &context) override {
    transport = context.resource<Transport>();
    address = context.settings<ConnectionSettings>().api_address;
  }
  void close() override {
    if (transport->closed)
      throw runtime_error("Close Remote API: Keep the Transport Open Until Its Dependents Close");
    ++closes;
  }
};
class FailedTestTemplate : public TestTemplate {
public:
  void initialize(dokime::templates::Context &) {
    opened_ = true;
    throw runtime_error("Initialize Fixture: Exercise Cleanup After an Initialization Failure");
  }
  void cleanup(dokime::templates::Context &context);

private:
  bool opened_ = false;
};
class LifecycleSuite : public Suite {
public:
  static Suite definition() {
    return Suite::from<LifecycleSuite>({}, {.identifier = "lifecycle.lifecycle", .templates = {Template::from<FailedTestTemplate>()}});
  }
};
class LifecyclePlugin : public Plugin {
public:
  LifecyclePlugin()
      : Plugin(Plugin::from<LifecyclePlugin>(
            "1.0.0", {.suites = {LifecycleSuite::definition()},
                      .operations = {snapshot(), check("lifecycle.cleaned", false), check("lifecycle.finalized", true)},
                      .settings = {PluginSettings::of<ConnectionSettings>()},
                      .resources = {PluginResource::of<RemoteApi>(), PluginResource::of<Transport>()},
                      .traceability = traceability})) {}
  static vector<TraceabilityEntry> traceability(dokime::operations::Context &context) {
    const auto &settings = context.settings<ConnectionSettings>();
    Value address, timeout;
    address.set_text(settings.api_address);
    timeout.set_number(settings.dll_timeout.count());
    return {{.identifier = "address", .value = address},
            {.identifier = "timeout", .value = timeout, .label = "Timeout", .unit = "s", .section = "Connection"}};
  }
  static OperationValue<string, string> snapshot() {
    return {.identifier = "lifecycle.snapshot", .handler = [](dokime::operations::Context &context, string) {
              return context.settings<ConnectionSettings>().api_address;
            }};
  }
  // Each Check Reports Whether the Plugin Ran One Activation's Lifecycle, Through Finalize When Asked.
  static OperationValue<bool, bool> check(string identifier, bool finalized) {
    return {.identifier = std::move(identifier), .handler = [finalized](dokime::operations::Context &context, bool) {
              const auto &plugin = context.plugin<LifecyclePlugin>();
              const bool active = plugin.cleanups == 1 && plugin.initializations == 1;
              if (!finalized)
                return active && plugin.finalizations == 0;
              return active && plugin.finalizations == 1 && plugin.api->closes == 1 && plugin.api->transport->closed;
            }};
  }
  void initialize(dokime::operations::Context &context) override {
    if (&context.plugin<LifecyclePlugin>() != this)
      throw runtime_error("Initialize Fixture: Retain the Author Plugin");
    if (api && (api->closes != 1 || !api->transport->closed))
      throw runtime_error("Reactivate Fixture: Close the Previous Activation's Resources");
    const auto previous = api;
    api = context.resource<RemoteApi>();
    if (api == previous || api != context.resource<RemoteApi>())
      throw runtime_error("Initialize Fixture: Open One Resource Instance per Activation");
    ++initializations;
  }
  void finalize(dokime::operations::Context &context) override {
    if (&context.plugin<LifecyclePlugin>() != this)
      throw runtime_error("Finalize Fixture: Retain the Author Plugin");
    ++finalizations;
  }
  shared_ptr<RemoteApi> api;
  unsigned cleanups = 0;
  unsigned initializations = 0;
  unsigned finalizations = 0;
};

/* === Templates === */

/* === Public Functions === */

void FailedTestTemplate::cleanup(dokime::templates::Context &context) {
  if (!opened_ || context.termination() != dokime::TERMINATION_FAILED)
    throw runtime_error("Clean Up Fixture: Preserve the Failed Initialization State and Termination");
  ++context.plugin<LifecyclePlugin>().cleanups;
}

/* === Private Functions === */

/* === Entry Point === */

int main() {
  LifecyclePlugin plugin;
  plugin.serve();
}
