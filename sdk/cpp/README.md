# Dokime C++ SDK

The C++20 SDK authors Dokime plugins with explicit plugin, suite and template
classes and ordinary operation handlers, and drives a running Dokime host as a
client. The [starter's plugin](https://github.com/stokker-technologies/dokime/blob/dev/sdk/cpp/examples/starter/src/plugin/main.cpp)
serves itself without arguments.

## Install

Each [release](https://github.com/stokker-technologies/dokime/releases) attaches
the SDK as a static, relocatable package per platform,
`dokime-cpp-<version>-x86_64-unknown-linux-gnu.tar.gz` and
`dokime-cpp-<version>-x86_64-pc-windows-msvc.tar.gz`, each with a `.sha256`. It
holds the headers, static libraries, their gRPC, protobuf and OpenSSL closure and
CMake packages, so a project builds without a package manager. See
[Development](#development) for the toolchain each package requires.

## Quick Start

With the [`dokime` command](https://github.com/stokker-technologies/dokime#install)
installed, create a starter that downloads and verifies the matching package:

```sh
dokime plugin new my-project --lang cpp
cd my-project
mise trust
dokime plugin dev .
```

Authoring libraries include `dokime/dokime.hpp` or `dokime/plugin.hpp` and link `Dokime::Plugin`,
which compiles no product gRPC stubs. Clients include `dokime/client.hpp` and link
`Dokime::Client`, which adds the client stubs on top of `Dokime::Plugin`.

The starter's `mise run build` builds Release plugin and client binaries and stages
the plugin's runtime files in `assets/plugin` for bundling. The `development`
CMake preset keeps Debug outputs in the build directory.

## Author a Plugin

Declare activation resources with `.resources = {dokime::PluginResource::of<RemoteApi>()}` in the plugin's contents, where `RemoteApi`
derives from `dokime::operations::Resource` and overrides `open(Context &)` and
`close()`. Handlers call `auto api = ctx.resource<RemoteApi>();` without naming the
plugin class. The SDK opens each type lazily under a lock once per activation,
then closes resources in reverse opening order. An unsuccessful `open` owns cleanup
of its partially initialized state.

Settings use typed classes and synchronous activation snapshots:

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
`ctx.settings<ConnectionSettings>().dll_timeout`. The inherited constructor loads
saved values before plugin initialization; Retry or restart refreshes the snapshot.
Settings use the library's defaults and inclusive bounds. Supported field types are
`bool`, `std::int64_t`, `double`, `std::string`, and `std::chrono::duration<double>`.
Its options are `description`, `minimum`, `maximum`, `choices` and `required`, enforced by the host.

Declare a credential once, list it with `.secrets = {api_token}` in the plugin's contents, and read it with
`ctx.secret(api_token)`:

```cpp
const dokime::operations::Secret api_token{.label = "Remote API Token", .identifier = "api_token"};
```

```cpp
#include <dokime/documents.hpp>
#include <dokime/plugin.hpp>

struct Confirmation : dokime::templates::Record<Confirmation> {
  bool confirmed = false;
  static dokime::templates::Row definition() {
    return {.label = "Confirmation", .fields = {dokime::templates::Field::of<&Confirmation::confirmed>("Confirmed")}};
  }
};

class ConfirmationTestTemplate : public dokime::templates::TestTemplate {
public:
  void confirm(dokime::templates::Context &ctx) {
    const auto answer = ctx.prompt("Continue?", {"Yes", "No"});
    ctx.record(Confirmation{.confirmed = answer == "Yes"});
  }
  bool confirmed(dokime::templates::Context &ctx) {
    return ctx.records<Confirmation, &ConfirmationTestTemplate::confirm>().last().confirmed;
  }
  static dokime::templates::Template definition() {
    const dokime::documents::Section section{.label = "Confirmation", .cards = {dokime::documents::Records{}}};
    const dokime::documents::Document report{.label = "Confirmation Report", .sections = {section}};
    auto confirm = dokime::templates::Step::method<&ConfirmationTestTemplate::confirm>("Confirm");
    auto confirmed = dokime::templates::Criterion::method<&ConfirmationTestTemplate::confirmed>("Confirmed");
    return dokime::templates::Template::from<ConfirmationTestTemplate>(
        {}, {.execution_document = report,
             .cycle_document = report,
             .steps = {confirm},
             .criteria = {confirmed},
             .records = {Confirmation::record()}});
  }
};

class CaptureSuite : public dokime::Suite {
public:
  static dokime::Suite definition() {
    auto value = dokime::Suite::from<CaptureSuite>({}, {.templates = {ConfirmationTestTemplate::definition()}});
    return value;
  }
};

class ExamplePlugin : public dokime::Plugin {
public:
  ExamplePlugin() : dokime::Plugin(dokime::Plugin::from<ExamplePlugin>("0.1.0", {.suites = {CaptureSuite::definition()}})) {}
};

int main() {
  ExamplePlugin plugin;
  plugin.serve();
}
```

Each template can declare one optional document per scope. The execution document
shows one run. The cycle document covers all runs of the template in the cycle,
or just the selected case's runs. Plots draw a trace per run and summaries show
a row per run. Reuse the same document for both scopes to share the layout.
Use `ctx.document(section, "confirmation")` to extend the execution document.

The suite is `capture`, the template is `capture.confirmation`, and its record is
`confirmation`, each stored under the plugin's identifier. Class names lose their `Plugin`, `Suite`
or `TestTemplate` suffix. Identifiers use snake case, while labels use Title Case.
Explicit identifiers and labels override the derived values. Empty identifiers
and duplicate declarations fail when the plugin is built.

`PluginContents` accepts `label`, `description`, `tags` and `attributes` before
`suites`. Omit `label` to derive it from the class name or, for the direct
constructor, the identifier. An explicit label cannot be blank.

`Plugin::from<T>`, `Suite::from<T>` and `Template::from<T>` use the existing
compiler-signature facility on MSVC, GCC and Clang. Declaration functions return
complete values; suites explicitly list their templates. `plugin.describe()`
returns product description values without starting a listener.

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

## Files a Device Writes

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

## State and Contexts

Plugin author classes may override `initialize(dokime::operations::Context&)` and
`finalize(dokime::operations::Context&)`. The SDK encodes them as protected
`<plugin>.initialize` and `<plugin>.finalize` operations with empty payloads.
Clock reads and waits use the library context. The product generator excludes
duplicate clock resources while retaining their operation dependencies.

Each execution owns a template instance shared by initialize, steps, observers,
criteria and cleanup. Use template fields for execution state. The optional
`initialize(Context&)` and `cleanup(Context&)` methods bind automatically.
Cleanup retains the instance after failed initialization and exposes its
termination through `ctx.termination()`.

Both contexts provide `ctx.plugin<T>()` for the actual author plugin object,
typed operation calls, host-clock sleep and time, cancellation, declared secrets
and saved settings. Only `dokime::templates::Context` provides execution identity,
parameters, prompts, records, statistics, progress, logs, traceability and
documents. Carrier contexts and the untyped host dispatcher are private.
Template contexts also capture files, publish artifacts, write notes with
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

## Plain Operations

```cpp
std::string echo(dokime::operations::Context &, std::string request) {
  return request;
}

const dokime::operations::OperationValue<std::string, std::string> echo_operation{.identifier = "example.echo", .handler = echo};
const dokime::Plugin plugin("example", "0.1.0", {.operations = {echo_operation}});
```

`ctx.operation(echo_operation)(request)` returns the typed response. Retry
policies require positive backoff. Authors declare no host requirements.

## Operation Calls

Both handler contexts support `ctx.operation("example.measure", dokime::json(R"({"channel":1})"))`,
returning a `google::protobuf::Struct`. The library owns JSON conversion, validation and child admission.

## Operation Lanes

`dokime::Lane` re-exports the library declaration. Create `auto instrument = Lane::serial("instrument");`, assign it with `OperationValue{..., .lane = instrument}`, and list it in the plugin's `.lanes = {instrument}`. `Lane::concurrent("workers", 4)` bounds concurrency; `Lane::unbounded("independent")` is unbounded. Plugin descriptions retain lane declarations and operation references; the library rejects undeclared references.

## Operation Failures and Records

Operation calls throw the library's `harmos::OperationError`, retaining kind, code,
message, action, operation and retry evidence. The plugin's `.failure = mapper` accepts an
exception mapper returning `std::optional<harmos::OperationError>`; unmapped exceptions
become Permanent with their text and handler identity.

Template and operation contexts write a record with `ctx.record(row)`, once a template or one of its
observers lists its type. A record written outside an execution reaches every execution
in the host call's capture set and no other execution.

## Configuration

`Plugin::serve()` selects library announcement from launch credentials,
self-registration from `DOKIME_REMOTE`, or standalone serving when neither is set.
Its executable links `Dokime::Client`; authoring-only consumers link `Dokime::Plugin`.
Programmatic registration accepts an address and otherwise binds `127.0.0.1:0`.
Closing the client closes its listeners and retains the host entries.

`connect(ConnectionSettings)` resolves `remote`, `DOKIME_REMOTE`, then the
working-directory `.env`. It accepts a direct HTTP origin with an explicit port or
a version 1 `.pair` file. Pairing endpoints are attempted in order, each within the
connection budget, retaining certificate pinning, credentials and host identity.

## Bound Client Handles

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

`client.plugins().register_plugin(ExamplePlugin{})` binds the library-owned listener,
waits for host readiness and binds the declared template types. `client.close()`
unregisters its plugins and closes their listeners. Managed bundle installation, typed stream subscription,
plugin notes and client invocation policy overrides require their upstream host
or carrier contracts.

`run()` starts on the first `next()`. `watch()` reattaches without starting work;
closing or destroying either progress stream releases only observation. Explicit
`stop()` and `cancel()` retain their host meanings. `seal()` returns the stable
product outcome. Lookups preserve cycle/case bindings and refuse foreign cases.
Finite resource lists and typed record/sample readers retain their first read cut.
Record and sample queries provide `read`, `count`, `last` and on-demand `pages`; samples take field and time
selections. `read()` without a limit loads every selected row into memory. Frozen schema bindings are
verified and shared by the client.

`client.run<T>(parameters, answers)` does all of the above for one case and returns the sealed execution:

```cpp
const dokime::Answers answers{.named = {{"Is the Door Closed?", {.choice = "Yes"}}, {"Look at the Indicator", {.values = {{"passed", true}}}}}};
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

Cycle/execution notes and artifacts return product values. Evidence downloads
verify retained length and SHA-256. `on_prompt` installs one optional answer
handler, which returns a choice, a form's values or `.cancelled = true`; close releases its observation and the channel. Explicit close reports
handler failures; destructors release resources without throwing. `harmos::OperationError` retains
the library failure in `.value`, including classification, code, action, cause,
details, diagnostics and host retry evidence.

## Development

From a [checkout of this repository](https://github.com/stokker-technologies/dokime#contributing):

```sh
mise -C sdk/cpp run prepare
mise -C sdk/cpp run format
mise -C sdk/cpp run check -- --preset tests
mise -C sdk/cpp run build -- --preset tests
mise -C sdk/cpp run test -- --preset tests
mise -C sdk/cpp run build -- --preset release --target dokime_testing
mise -C sdk/cpp run package
mise -C sdk/cpp run consumer
```

`package -- --preset release` writes `target/cp/release/dokime-cpp-<version>-<target>.tar.gz`
and its `.sha256`: headers, the static SDK and library archives, the static gRPC,
protobuf and OpenSSL closure with their code generators, relocatable CMake packages,
`dokime-cpp.json` (build type, compiler, runtime, dependency versions) and
`THIRD-PARTY-NOTICES`. Test-enabled packages also carry Catch2 for SDK test consumers.
Packaging consumes the matching build and never compiles. A project sets the extracted root in `CMAKE_PREFIX_PATH`,
or passes `DOKIME_SDK_URL` and `DOKIME_SDK_SHA256` as the starter's presets do, and
builds without a package manager. Bundles require CMake 4.2 or newer (the starter
pins 4.5.2); earlier CMake finders do not recognize the native dependency layout.
Windows consumers use the MSVC toolset recorded
in the manifest and `CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreadedDLL` before `project()`.
Linux consumers use the recorded compiler major version, the C++11 libstdc++ ABI,
and glibc no older than the recorded version. Other compiler, standard-library or
runtime combinations require a source build of the SDK and its dependencies;
cross-toolchain ABI compatibility is not promised. `consumer -- --source PATH`
builds a project against the package of the selected preset. SDK tests accept
`build -- --sdk-package PATH` and `test -- --sdk-package PATH`, where PATH is an
extracted SDK or its archive; they compile only the tests and examples against it.

Native dependency versions follow the pinned library's vcpkg baseline. They build
once, in Release, as static libraries on the dynamic release runtime
(`x64-windows-static-md-release`, `x64-linux-release`); Debug SDK builds use that
runtime on Windows too. Catch2 installs only when stories are configured. These
tasks use this checkout's `target/cp/` and Debug test preset. The tests cover
class composition, independent binding, duplicate refusal, primitive conversion,
dotenv parsing and managed/remote calls. The C++ thermal host fixture is the
`dokime-system-suite` target. Native Windows and Linux proof are independent.

Use fresh development storage when changing evidence schemas; preserve existing
roots.
