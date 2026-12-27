---
title: C++
description: Write tests and drive hosts from C++20.
---

The C++20 SDK writes test plugins and drives a running host.

The ideas are the same in every language, and the guides on [tests](../tests/parameters.md) and
[plugins](../plugins/project.md) explain them with Python examples. This page shows how each one is written in C++.

## Start a Project

```sh
dokime plugin new my-project --lang cpp
cd my-project
mise trust
dokime plugin dev .
```

The project downloads the prebuilt SDK of the matching [release](https://github.com/stokker-technologies/dokime/releases) and
checks it, so no package manager is needed. See [Toolchain](#toolchain) for the compilers it fits.

Plugins include `dokime/plugin.hpp` and link `Dokime::Plugin`. Clients include `dokime/client.hpp` and link
`Dokime::Client`.

## A Complete Test

Hold a load, sample the output and check that it stays in regulation, at three currents:

```cpp title="src/plugin/suites/power.hpp"
#pragma once
#include <chrono>
#include <string>

#include <dokime/documents.hpp>
#include <dokime/plugin.hpp>

using namespace dokime::templates;
using namespace dokime::documents;

struct Rail : Stream<Rail> {
  double voltage = 0;
  static Row definition() {
    return {.label = "Rail", .fields = {Field::of<&Rail::voltage>("Output Voltage", {.unit = "V"})}};
  }
};

class RailObserver {
public:
  Rail sample(dokime::operations::Context &) {
    return {.voltage = 12.0};
  }
};

struct LoadParameters {
  double load = 10.0;
  static std::vector<Parameter> definition() {
    return {Parameter::of<&LoadParameters::load>("Load", {.unit = "A", .sweep = {10.0, 20.0, 40.0}})};
  }
};

class LoadTest : public TestTemplate {
public:
  LoadParameters parameters;

  void hold(Context &ctx) {
    ctx.note("Holding " + std::to_string(parameters.load) + " A");
    ctx.sleep(std::chrono::seconds(5));
  }

  Check regulated(Context &ctx) {
    const auto voltage = ctx.statistics(Rail::field(&Rail::voltage));
    return {.label = "Lowest Voltage", .value = voltage.min, .min = 11.88, .unit = "V"};
  }

  static Template definition() {
    const TimeSeries rail{.label = "Rail", .y = {Rail::field(&Rail::voltage)}};
    const Section output{.label = "Output", .cards = {rail}};
    const Document report{.label = "Load Test", .sections = {output}};
    return Template::from<LoadTest>({}, {.execution_document = report,
                                         .steps = {Step::method<&LoadTest::hold>("Hold")},
                                         .criteria = {Criterion::method<&LoadTest::regulated>("Output in Regulation")},
                                         .observers = {Observer::from<RailObserver>({.interval = std::chrono::milliseconds(50)})}});
  }
};

class PowerSuite : public dokime::Suite {
public:
  static dokime::Suite definition() {
    return dokime::Suite::from<PowerSuite>({}, {.identifier = "my_project.power", .templates = {LoadTest::definition()}});
  }
};
```

List the suite in the plugin with `.suites = {PowerSuite::definition()}`.

## Names and Documents

Each template can declare one optional document per scope. The execution document
shows one run. The cycle document covers all runs of the template in the cycle,
or just the selected case's runs. Plots draw a trace per run and summaries show
a row per run. Reuse the same document for both scopes to share the layout.
Use `ctx.document(section, "confirmation")` to extend the execution document.

Class names lose their `Plugin`, `Suite` or `TestTemplate` suffix. Identifiers use snake case, while labels use Title Case.
Explicit identifiers and labels override the derived values. The SDK puts the plugin's identifier in front of a suite's, so
`power` and `my_project.power` name the same one. Up to version 0.1.28 it doesn't, so state the full form there. Empty
identifiers and duplicate declarations fail when the plugin is built.

`PluginContents` accepts `label`, `description`, `tags` and `attributes` before
`suites`. Omit `label` to derive it from the class name or, for the direct
constructor, the identifier. An explicit label cannot be blank.

Declaration functions return complete values, and a suite lists its templates. `plugin.describe()` returns the
plugin's description without connecting to a host.

## Streams, Records and Observers

A struct is the stream or the record. Its `definition()` states each field's label and unit once; plots, tiles,
tables and reports take them from there:

```cpp
using namespace dokime::templates;

struct Rail : Stream<Rail> {
  double voltage = 0;
  double current = 0;
  static Row definition() {
    return {.label = "Output Rail",
            .fields = {Field::of<&Rail::voltage>("Output Voltage", {.unit = "V"}),
                       Field::of<&Rail::current>("Load Current", {.unit = "A"})}};
  }
};
struct Trip : Record<Trip> {
  std::string reason;
  static Row definition() {
    return {.label = "Protection Trip", .fields = {Field::of<&Trip::reason>("Reason")}};
  }
};
```

A field is a `bool`, a 32 or 64 bit integer, `float`, `double`, `std::string` or `std::vector<std::uint8_t>`. Records also
hold `std::optional` and `std::vector` of these. List every member in `.fields`; a row that leaves one out
is refused. The identifier comes from the struct's name unless `.identifier` states it, and never from a label.

An observer is a class whose `sample` returns the row its stream captures. One instance serves a sampling period; its
members hold the device and its destructor releases it:

```cpp
class RailObserver {
public:
  Rail sample(dokime::operations::Context &ctx) {
    const auto reading = supply_.read();
    if (reading.tripped)
      ctx.record(Trip{.reason = reading.fault});
    return {.voltage = reading.voltage, .current = reading.current};
  }

private:
  Supply supply_;
};

const auto rail = Observer::from<RailObserver>({.interval = std::chrono::milliseconds(50), .records = {Trip::record()}});
```

For a fast stream, write `std::vector<Rail> sample(dokime::operations::Context &, const SampleWindow &window)` and return
exactly `window.count` rows. A template that lists the observer in `.observers` captures its stream and holds its records
without listing them again; `.streams` names only streams that no observer listed there feeds. Several streams with the
same fields each take a name, as in `.streams = {Rail::named("Channel 2", "channel_2")}`.

One read that fills several streams returns their rows together, from one observer:

```cpp
class SupplyObserver {
public:
  std::tuple<Rail, Heatsink> sample(dokime::operations::Context &) {
    const auto reading = supply_.read();
    return {Rail{.voltage = reading.voltage, .current = reading.current}, Heatsink{.temperature = reading.temperature}};
  }

private:
  Supply supply_;
};
```

In a tuple, `std::optional<Rail>` leaves a stream out of some samples and `std::vector<Rail>` returns any number of rows.
A failed sample stays a gap in every stream while sampling goes on; `.strict = true` ends the execution instead.

A step that reads many samples at once, such as an oscilloscope trace, writes them to a stream that the template lists in
`.streams` and no observer feeds:

```cpp
void capture(Context &ctx) {
  const std::vector<Waveform> rows = scope_.read();
  ctx.sample(rows, {.interval = std::chrono::microseconds(1)});
}
```

`.start` is the first row's time. Without it the last row lands now, or the first follows the stream's last sample if that
is later; a `.start` before that sample is refused. A long call is sent in parts, so one that is cut short keeps the
samples already accepted, and a retried step adds its samples after those of the failed attempt.
A run that ends without a row in such a stream logs a warning that names it.

Documents and queries name fields through the struct, so a mistyped one does not compile:

```cpp
using namespace dokime::documents;

const auto voltage = Rail::field(&Rail::voltage);
const TimeSeries plot{.label = "Rail", .y = {voltage}, .filters = {voltage > 0.5}, .markers = {Trip::record()}};
const Tile minimum{.label = "Minimum Voltage", .value = voltage.min()};
const auto at_trip = voltage.at(Trip::record(), std::chrono::milliseconds(500));
```

A comparison builds a filter that the host evaluates; using one in an `if` does not compile. Use
`field("other_plugin.stream", "value")` only for a stream another plugin owns or a name decided at run time.

## Parameters

A template's `parameters` member is a struct whose initializers are the defaults:

```cpp
struct SweepParameters {
  double nominal = 12.0;
  std::vector<double> loads{0.0, 1.0};
  static std::vector<Parameter> definition() {
    return {Parameter::of<&SweepParameters::nominal>("Nominal Voltage", {.unit = "V", .min = 0.0}),
            Parameter::of<&SweepParameters::loads>("Loads", {.unit = "A"})};
  }
};
class SweepTestTemplate : public TestTemplate {
public:
  SweepParameters parameters;
  static Template definition();
};
```

Handlers read `parameters.nominal`. Each parameters value creates one case, as in
`client.cases().create<SweepTestTemplate>({{.nominal = 12.0}, {.nominal = 24.0}})`. State `.required = true` for a value
the operator must supply. `.sweep = {5.0, 12.0}` runs one case per value; start its member at the first of them. A
`dokime::File` member starts at `File::shipped("assets/project.xml")` when the plugin ships a default.

## State, Prompts, Checks and Cases

Plugin author classes may override `initialize(dokime::operations::Context&)` and
`finalize(dokime::operations::Context&)`. 
Each execution owns a template instance shared by initialize, steps, observers,
criteria and cleanup. Use template fields for execution state. The optional
`initialize(Context&)` and `cleanup(Context&)` methods bind automatically.
Cleanup also runs after a failed initialization, and `ctx.termination()` tells it how the run ended.

Both contexts provide `ctx.plugin<T>()` for the plugin object,
typed operation calls, host-clock sleep and time, cancellation, declared secrets
and saved settings. Only `dokime::templates::Context` provides execution identity,
parameters, prompts, records, statistics, progress, logs, traceability and
documents. Template contexts also capture files, publish artifacts, write notes with
`ctx.note("Cable 2 Replaced")` and read the host process environment.

`ctx.artifact("scope/burst-01.png", std::filesystem::path("burst-01.png"), {.caption = "Load Step at 5 A"})` attaches a
file, which is sent in parts, so its size does not matter; a vector of bytes works too. The folder comes from the name,
and the type from its extension unless `.mime` states it. The caption shows beside the file in the app and the report.

`ctx.prompt("Continue?", {"Yes", "No"})` asks a question and returns the choice. A form is a struct whose fields are
declared like parameters:

```cpp
struct Inspection {
  std::string note;
  std::optional<double> supply;
  static dokime::templates::Prompt definition() {
    using dokime::templates::Parameter;
    return {.label = "Charger Inspection",
            .fields = {Parameter::of<&Inspection::note>("Note"),
                       Parameter::of<&Inspection::supply>("Supply Voltage", {.unit = "V", .required = true})}};
  }
};
const auto inspection = ctx.prompt(Inspection{.note = previous}, "Look at the Indicator");
```

It opens with the values given and returns the values submitted. An optional field may stay blank unless it is
`required`. Dokime adds Submit and Cancel, and choices take the place of Submit. Cancelling throws
`dokime::templates::PromptCancelled`, which fails the step without another attempt unless it is caught.

`ctx.record` returns the acknowledged ordinal. `ctx.records<Confirmation>().last()`
refuses an empty selection; `count()` reports the population. Name a step, as in
`ctx.records<Confirmation, &ConfirmationTestTemplate::confirm>()`, to read only what it wrote.
`ctx.statistics(Rail::field(&Rail::voltage))` summarizes a declared field, and takes a step the same way.
Its `min`, `max`, `first` and `last` have the field's own type, so a `std::uint64_t` counter stays exact;
the mean, deviation, median and percentiles are `double`, and `sum()` is 64 bits wide and throws
`std::overflow_error` past that. A field without values is refused; `ctx.samples<Rail>().count()` answers
whether there are any. Anything calculated from a field has no statistics.

A criterion's method returns a `bool`, or what it judged as one `Check` or a `std::vector<Check>`:

```cpp
std::vector<dokime::templates::Check> supply(dokime::templates::Context &ctx) {
  const auto voltage = ctx.statistics(Rail::field(&Rail::voltage));
  return {{.label = "Lowest Voltage", .value = voltage.min, .min = 11.8, .unit = "V"},
          {.label = "Firmware", .value = firmware, .equals = "1.4.2"}};
}
```

Dokime judges each check and shows its value beside its limits in the app and the report; the
criterion passes when every check does. Limits are inclusive, numbers compare exactly and a value that
is not a number fails. An empty list, or a check without a limit, is an error, as is a criterion that throws.

A case runs every declared step and criterion in order. When the parameters decide what runs,
give the template a `materialize()` that returns the `Case`; whatever it leaves out stays as declared:

```cpp
void measure(dokime::templates::Context &ctx, std::int64_t channel);

dokime::templates::Case materialize() {
  std::vector<dokime::templates::Step> steps;
  for (const auto channel : parameters.channels)
    steps.push_back(dokime::templates::Step::method<&ChannelsTestTemplate::measure>(
        "Channel " + std::to_string(channel), {.identifier = "channel_" + std::to_string(channel), .arguments = {channel}}));
  return {.steps = std::move(steps)};
}
```

`materialize()` runs again when the case does, so build the case from the parameters alone.
When several steps run one method, name the one to read by its identifier, as in
`ctx.records<Reading>("channel_2")`; reading them by the method is refused, and the message lists
the identifiers. A client passes the same identifier: `execution.records<Reading>({}, "channel_2")`.

## Files and Logs

`Source` names files on the plugin's machine, the host's, or a remote one: `Source::plugin(path)`, `Source::host(path)`,
`Source::ftp(url)` and `Source::ssh(host, path)`. Without `.include` the path is one file; `.exclude` skips files, `.newest`
keeps the newest file of each include, and a remote source takes a `Secret`. SSH needs a host built with SSH support.

```cpp
void soak(Context &ctx) {
  ctx.copy(Source::plugin("/etc/device/config.toml"), "config.toml");
  const auto logs = ctx.stream(Source::plugin("/var/log/device", {.include = {"*.log"}}), "logs", {.interval = std::chrono::milliseconds(500)});
  ctx.sleep(std::chrono::minutes(1));
  const auto held = logs.stop(ctx);
  ctx.note("Captured " + std::to_string(held.artifacts.size()) + " Logs With " + std::to_string(held.gaps.size()) + " Gaps");
}
```

`copy` takes the files once, `stream` appends each file's new bytes to one growing artifact, and `mirror` copies every
new or changed file whole, keeping its latest version. The interval is one second unless stated; `.interval_setting`
names a plugin duration setting that replaces it. Any later handler may stop a capture, and the end of the execution
stops the rest. Each gap says where a file stopped continuing and why.

A text observer follows its source and searches every complete new line:

```cpp
struct DeviceLog : TextObserver<DeviceLog> {
  static Source source() {
    return Source::plugin("/var/log/device", {.include = {"*.log"}});
  }
  static std::vector<Pattern> patterns() {
    return {{"error", R"(ERROR (?P<code>\d+))"}};
  }
};
```

List it with `Observer::from<DeviceLog>()`. Every hit writes a `LogMatch` with its `pattern`, `file`, `line` and named
`groups`, read back as `ctx.records<LogMatch>(DeviceLog::matches())`, and `DeviceLog::stream()` counts the hits. Patterns
are RE2, which has no lookaround or backreferences; the plugin refuses to load with one that does not compile. A
static `label()` or `identifier()` names the stream otherwise, and `LogHits sample(dokime::operations::Context &, const
std::vector<Line> &)` handles the lines another way. A `BinaryObserver` follows one file and passes its new bytes to
`Trace sample(dokime::operations::Context &, const std::vector<std::uint8_t> &)`.

## Operations

```cpp
std::string echo(dokime::operations::Context &, std::string request) {
  return request;
}

const dokime::operations::OperationValue<std::string, std::string> echo_operation{.identifier = "example.echo", .handler = echo};
const dokime::Plugin plugin("example", "0.1.0", {.operations = {echo_operation}});
```

`ctx.operation(echo_operation)(request)` returns the typed response. Retry
policies require positive backoff.

### Call an Operation by Name

Both handler contexts support `ctx.operation("example.measure", dokime::json(R"({"channel":1})"))`,
returning a `google::protobuf::Struct`.

### Lanes

A lane limits how many operations run at once. Create `auto instrument = Lane::serial("instrument");`, assign it with `OperationValue{..., .lane = instrument}`, and list it in the plugin's `.lanes = {instrument}`. `Lane::concurrent("workers", 4)` bounds concurrency; `Lane::unbounded("independent")` is unbounded. A lane that the plugin does not list is refused.

### Failures

Operation calls throw `harmos::OperationError`, with the kind, code, message, action, operation and retry advice. The plugin's `.failure = mapper` accepts an
exception mapper returning `std::optional<harmos::OperationError>`; unmapped exceptions
become Permanent failures with their text.

Template and operation contexts write a record with `ctx.record(row)`, once a template or one of its
observers lists its type. A record written outside an execution reaches every execution
that is capturing at that moment.

## Resources, Settings and Secrets

Declare a resource, such as an open connection, with `.resources = {dokime::PluginResource::of<RemoteApi>()}` in the plugin's contents, where `RemoteApi`
derives from `dokime::operations::Resource` and overrides `open(Context &)` and
`close()`. Handlers call `auto api = ctx.resource<RemoteApi>();` without naming the
plugin class. Each resource opens on first use and stays open until the plugin stops,
then they close in reverse order. An `open` that fails cleans up after itself.

Settings are typed classes:

```cpp
class ConnectionSettings : public dokime::operations::Settings {
public:
  using Settings::Settings;
  const std::string api_address = setting<std::string>("Remote API Address", "api_address", "127.0.0.1:30059");
  const std::chrono::duration<double> dll_timeout =
      setting("DLL Host Timeout", "dll_timeout", std::chrono::duration<double>(5),
              {.minimum = std::chrono::seconds(0), .maximum = std::chrono::seconds(30)});
};
```

List it with `.settings = {dokime::PluginSettings::of<ConnectionSettings>()}` and read
`ctx.settings<ConnectionSettings>().dll_timeout`. The values are read when the plugin starts;
restart it to apply a change. Bounds are inclusive. Supported field types are
`bool`, `std::int64_t`, `double`, `std::string`, and `std::chrono::duration<double>`.
Its options are `description`, `minimum`, `maximum`, `choices` and `required`, enforced by the host.

Declare a credential once, list it with `.secrets = {api_token}` in the plugin's contents, and read it with
`ctx.secret(api_token)`:

```cpp
const dokime::operations::Secret api_token{.label = "Remote API Token", .identifier = "api_token"};
```

## Connect to a Host

`Plugin::serve()` connects to the host that started the plugin, or to the one in `DOKIME_REMOTE`. Its executable links
`Dokime::Client`.

`connect(ConnectionSettings)` resolves `remote`, `DOKIME_REMOTE`, then the
working-directory `.env`. It accepts a direct HTTP origin with an explicit port or
a `.pair` file, whose addresses are tried in order.

## Run Tests From a Client

```cpp
#include <dokime/client.hpp>

auto client = dokime::connect();
client.plugins().register_plugin(ExamplePlugin{});
auto cases = client.cases().create<ConfirmationTestTemplate>();
auto cycle = client.cycle("Capture");
for (const auto &test_case : cases) {
  auto execution = cycle.execution(test_case);
  auto progress = execution.run();
  while (const auto update = progress.next()) {
    // Observe Until the Host Seals the Execution.
  }
  const auto outcome = execution.seal();
}
cycle.seal();
const auto archive = cycle.evidence();
client.close();
```

`client.plugins().register_plugin(ExamplePlugin{})` serves the plugin from this program and waits until the host has loaded
it. `client.close()` unregisters it.

`run()` starts on the first `next()`, and `watch()` follows an execution without starting it. Closing either only stops
watching; `stop()` stops the run. `seal()` returns the outcome.
Record and sample queries provide `read`, `count`, `last` and on-demand `pages`; samples take field and time
selections. `read()` without a limit loads every selected row into memory.

`client.run<T>(parameters, answers)` does all of the above for one case and returns the sealed execution:

```cpp
const dokime::Answers answers{.named = {{"Is the Door Closed?", {.choice = "Yes"}}, {"Look at the Indicator", {.values = {{"passed", {true}}}}}}};
auto run = client.run<LoadSweepTestTemplate>({.loads = {0.0, 1.0}}, answers);
const auto passed = run.outcome().status == dokime::ResultStatus::Passed;
```

A field left out keeps what the step prefilled, and `.otherwise` takes a function for every prompt not named. A prompt
without an answer stops the run and throws, and so does a name no prompt asked. `run_all` runs every case in one cycle.

Tests take the client from a host of their own. Link `Dokime::Testing` and include `dokime/testing.hpp`:

```cpp
dokime::testing::TestHost host;
host.client().plugins().register_plugin(ExamplePlugin{});
auto run = host.client().run<LoadSweepTestTemplate>({.loads = {0.0, 1.0}}, answers);
```

`TestHost` starts the installed `dokime` command as an empty host with a temporary folder and credentials of its own, and
deletes both when it closes. The host also ends when the test is killed. On Linux it ends with the thread that started it,
so start it from the thread that runs the test.

Evidence downloads are checked against their SHA-256. `on_prompt` installs one optional answer
handler, which returns a choice, a form's values or `.cancelled = true`. `close()` reports a handler's
failure, while a destructor never throws.

## Toolchain

The prebuilt SDK is one archive per system, `dokime-cpp-<version>-<target>.tar.gz`, with headers, static libraries and CMake
packages. To use it without the starter, set the unpacked folder in `CMAKE_PREFIX_PATH`.

- **CMake** 4.2 or newer.
- **Linux**: the GCC major version recorded in `dokime-cpp.json`, the C++11 libstdc++ ABI, and glibc no older than the
  recorded version.
- **Windows**: the MSVC toolset recorded there, with `CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL` set before `project()`.

Any other combination needs a build of the SDK from source.
