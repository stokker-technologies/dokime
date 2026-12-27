/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "../src/inputs.hpp"
#include "dokime/detail/transfers.hpp"
#include "dokime/documents.hpp"
#include "dokime/parameters.hpp"
#include "dokime/plugin.hpp"
#include <barrier>
#include <catch2/catch_test_macros.hpp>
#include <catch2/matchers/catch_matchers.hpp>
#include <chrono>
#include <fstream>
#include <future>
#include <limits>
#include <optional>
#include <tuple>
#include <vector>

using dokime::File;
using dokime::Plugin;
using dokime::Suite;
using dokime::operations::OperationPolicy;
using dokime::operations::OperationValue;
using dokime::operations::RetryPolicy;
using dokime::operations::Settings;
using dokime::operations::Visibility;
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
using dokime::templates::Template;
using harmos::Declarations;
using std::int64_t;
using std::invalid_argument;
using std::make_shared;
using std::numeric_limits;
using std::size_t;
using std::string;
using std::chrono::duration;
using std::chrono::milliseconds;
using std::chrono::seconds;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace {
struct AcceptedReading : Record<AcceptedReading> {
  bool accepted = false;
  static Row definition() {
    return {.label = "Unrelated Label", .fields = {Field::of<&AcceptedReading::accepted>("Accepted")}};
  }
};
struct OutletTemperature : Stream<OutletTemperature> {
  double value = 0;
  static Row definition() {
    return {.label = "Unrelated Temperature Label", .fields = {Field::of<&OutletTemperature::value>("Outlet Temperature", {.unit = "°C"})}};
  }
};
class OutletObserver {
public:
  OutletTemperature sample(dokime::operations::Context &) {
    return {.value = 20.0};
  }
};
class HTTPAccuracyTestTemplate : public dokime::templates::TestTemplate {
public:
  void readVoltage(Context &) {}
  bool readingOK(Context &) {
    return true;
  }
  static Template definition() {
    auto read = Step::method<&HTTPAccuracyTestTemplate::readVoltage>(
        "Completely Different Label",
        {.policy = OperationPolicy{.retries = RetryPolicy{.total_attempts = 3, .initial = milliseconds(100)}}, .replay_safe = true});
    auto ok = Criterion::method<&HTTPAccuracyTestTemplate::readingOK>("Another Label");
    return Template::from<HTTPAccuracyTestTemplate>(
        {}, {.steps = {read}, .criteria = {ok}, .observers = {Observer::from<OutletObserver>()}, .records = {AcceptedReading::record()}});
  }
};
class VoltageTestTemplate : public dokime::templates::TestTemplate {
public:
  void read_voltage(Context &) {}
  static Template definition() {
    auto read = Step::method<&VoltageTestTemplate::read_voltage>("Read", {.identifier = "take"});
    return Template::from<VoltageTestTemplate>({}, {.steps = {read}, .records = {AcceptedReading::named("Reading", "exact")}});
  }
};

struct Unlabelled : Stream<Unlabelled> {
  double value = 0;
  static Row definition() {
    return {.fields = {Field::of<&Unlabelled::value>(" ")}};
  }
};
struct Sweep : Stream<Sweep> {
  std::vector<double> points;
  static Row definition() {
    return {.fields = {Field::of<&Sweep::points>("Points")}};
  }
};
struct Twice : Record<Twice> {
  double value = 0;
  static Row definition() {
    return {.fields = {Field::of<&Twice::value>("Value"), Field::of<&Twice::value>("Value")}};
  }
};
struct EveryMember : Record<EveryMember> {
  bool flag = false;
  std::int32_t small = 0;
  std::uint64_t large = 0;
  float single = 0;
  double number = 0;
  string text;
  std::vector<std::uint8_t> bytes;
  std::optional<double> optional_number;
  std::optional<string> optional_text;
  std::vector<string> texts;
  std::vector<std::vector<std::uint8_t>> blobs;
};
struct Partial : Record<Partial> {
  double listed = 0;
  double forgotten = 0;
  static Row definition() {
    return {.fields = {Field::of<&Partial::listed>("Listed")}};
  }
};
struct Gauge : Stream<Gauge> {
  std::optional<double> pressure;
  static Row definition() {
    return {.label = "Gauge", .fields = {Field::of<&Gauge::pressure>("Pressure")}};
  }
};
struct GaugeObserver {
  Gauge sample(dokime::operations::Context &) {
    return {};
  }
};
struct SupplyObserver {
  std::tuple<OutletTemperature, std::optional<Gauge>, std::vector<OutletTemperature>> sample(dokime::operations::Context &) {
    return {};
  }
};
struct FastObserver {
  std::vector<OutletTemperature> sample(dokime::operations::Context &, const SampleWindow &window) {
    return std::vector<OutletTemperature>(window.count);
  }
};
struct SupplyParameters {
  double voltage = 230.0;
  std::uint64_t samples = UINT64_MAX;
  std::int32_t offset = -3;
  bool enabled = true;
  double load = 80.0;
  std::vector<double> ladder{10.0, 20.0};
  std::optional<string> note;
  double measured = 0;
  static std::vector<Parameter> definition() {
    return {Parameter::of<&SupplyParameters::voltage>("Voltage", {.unit = "V", .min = 0.0, .max = 300.0}),
            Parameter::of<&SupplyParameters::samples>("Samples"),
            Parameter::of<&SupplyParameters::offset>("Offset", {.identifier = "shift", .choices = {-3, 3}}),
            Parameter::of<&SupplyParameters::enabled>("Enabled"),
            Parameter::of<&SupplyParameters::load>("Load", {.sweep = {80.0, 100.0}}),
            Parameter::of<&SupplyParameters::ladder>("Ladder", {.min_items = 1, .max_items = 8}),
            Parameter::of<&SupplyParameters::note>("Note"),
            Parameter::of<&SupplyParameters::measured>("Measured", {.required = true})};
  }
};
struct Drifting {
  double load = 5.0;
  static std::vector<Parameter> definition() {
    return {Parameter::of<&Drifting::load>("Load", {.sweep = {80.0, 100.0}})};
  }
};
struct Infinite {
  double load = numeric_limits<double>::infinity();
  static std::vector<Parameter> definition() {
    return {Parameter::of<&Infinite::load>("Load")};
  }
};
struct ProjectParameters {
  File project = File::shipped(shipped);
  static std::vector<Parameter> definition() {
    return {Parameter::of<&ProjectParameters::project>("Project File", {.media_types = {"application/xml"}})};
  }
  inline static string shipped;
};
struct ProjectTestTemplate : dokime::templates::TestTemplate {
  ProjectParameters parameters;
};

// Declares One Template Holding These Members, as a Plugin Would.
Plugin declare(dokime::templates::TemplateOptions members) {
  Template value("Declared");
  value.members = std::move(members);
  return Plugin("bench", "1.0.0", {.suites = {{"bench.suite", {value}}}});
}
} // namespace

/* === Templates === */

namespace {
template <class T> OperationValue<T, T> echo(string identifier) {
  return {.identifier = std::move(identifier), .handler = [](dokime::operations::Context &, T request) {
            return request;
          }};
}
template <class T> void roundtrip(const T &value) {
  const auto bytes = dokime::templates::detail::pack<T>(value).SerializeAsString();
  const auto decoded = dokime::templates::detail::decode<T>(bytes);
  REQUIRE(decoded == value);
}
} // namespace

/* === Public Functions === */

class AccuracySuite : public Suite {
public:
  static Suite definition() {
    return Suite::from<AccuracySuite>({}, {.identifier = "example.accuracy", .templates = {HTTPAccuracyTestTemplate::definition()}});
  }
};
class ExamplePlugin : public Plugin {
public:
  ExamplePlugin() : Plugin(Plugin::from<ExamplePlugin>("1.0.0", {.suites = {AccuracySuite::definition()}})) {}
};

TEST_CASE("Author Classes Describe Explicit Suite and Template Membership") {
  const ExamplePlugin plugin;
  const auto value = plugin.describe();
  REQUIRE(value.identifier == "example");
  REQUIRE(value.suites.at(0).identifier == "example.accuracy");
  REQUIRE(value.suites.at(0).label == "Accuracy");
  REQUIRE(value.suites.at(0).templates.at(0).identifier == "example.accuracy.http_accuracy");
  REQUIRE(value.suites.at(0).templates.at(0).label == "HTTP Accuracy");
  REQUIRE(value.suites.at(0).templates.at(0).steps.at(0).identifier == "example.accuracy.http_accuracy.read_voltage");
  REQUIRE(value.records.at(0).identifier == "example.accepted_reading");
}

TEST_CASE("Plugin Metadata Requires a Label and Derives It Only When Absent") {
  auto plugin = Plugin::from<ExamplePlugin>("1.0.0", {}, "meter");
  const Plugin moved(std::move(plugin));
  REQUIRE(moved.describe().label == "Example");
  REQUIRE(Plugin("power_meter", "1.0.0").describe().label == "Power Meter");
  REQUIRE(Plugin::from<ExamplePlugin>("1.0.0", {.label = "Bench Meter"}).describe().label == "Bench Meter");
  REQUIRE_THROWS_WITH(Plugin("meter", "1.0.0", {.label = " "}), "Declare Plugin meter: Give It a Label");
}

TEST_CASE("Member Spelling Variants Produce the Same Operation Identity") {
  for (const auto &name : {"ReadVoltage", "readVoltage", "read_voltage"}) {
    Template value("VoltageTestTemplate");
    value.members.steps.push_back(Step(name, "Unrelated Label", [](Context &) {
    }));
    const Plugin plugin("names", "1.0.0", {.suites = {{"names.accuracy", {value}}}});
    REQUIRE(plugin.describe().suites.at(0).templates.at(0).steps.at(0).identifier == "names.accuracy.voltage.read_voltage");
  }
}

TEST_CASE("Grouped Templates Bind Independently and Explicit Identifiers Win") {
  const auto local = VoltageTestTemplate::definition();
  const Plugin first("one", "1.0.0", {.suites = {{"one.accuracy", {local}}}});
  const Plugin second("two", "1.0.0", {.suites = {{"two.production", {local}}}});
  const auto first_suites = first.describe().suites;
  REQUIRE(first_suites.at(0).templates.at(0).identifier == "one.accuracy.voltage");
  REQUIRE(first_suites.at(0).templates.at(0).steps.at(0).identifier == "one.accuracy.voltage.take");
  REQUIRE(first.describe().records.at(0).identifier == "one.exact");
  REQUIRE(second.describe().records.at(0).identifier == "two.exact");
  REQUIRE_FALSE(local.identifier.has_value());
}

TEST_CASE("Identifiers Take the Plugin Prefix Exactly Once") {
  const auto declare = [](const string &prefix, std::optional<string> suite) {
    Template value("ThermalSoakTestTemplate", {}, prefix.empty() ? std::optional<string>{} : prefix + "thermal_soak");
    value.members.steps.push_back(Step("heat", "Heat",
                                       [](Context &) {
                                       },
                                       {.identifier = prefix + "heat"}));
    const OperationValue<string, string> echo{.identifier = prefix + "echo", .handler = [](dokime::operations::Context &, string request) {
                                                return request;
                                              }};
    return Plugin(
               "bench", "1.0.0",
               {.suites = {Suite::from<AccuracySuite>({}, {.identifier = std::move(suite), .templates = {value}})}, .operations = {echo}})
        .describe();
  };
  const auto serves = [](const auto &described, const string &identifier) {
    return std::ranges::any_of(described.operations, [&](const auto &operation) {
      return operation.identifier == identifier;
    });
  };
  // The Identifier a Class Gives and One Stated in Full Name the Same Suite.
  for (const auto &stated : {std::optional<string>{}, std::optional<string>("accuracy"), std::optional<string>("bench.accuracy")}) {
    const auto described = declare("", stated);
    REQUIRE(described.suites.at(0).identifier == "bench.accuracy");
    REQUIRE(described.suites.at(0).templates.at(0).identifier == "bench.accuracy.thermal_soak");
    REQUIRE(described.suites.at(0).templates.at(0).steps.at(0).identifier == "bench.accuracy.thermal_soak.heat");
    REQUIRE(serves(described, "bench.echo"));
  }
  // Templates, Members and Operations Stated in Full Stay as Written.
  const auto full = declare("bench.", {});
  REQUIRE(full.suites.at(0).templates.at(0).identifier == "bench.thermal_soak");
  REQUIRE(full.suites.at(0).templates.at(0).steps.at(0).identifier == "bench.heat");
  REQUIRE(serves(full, "bench.echo"));
}

TEST_CASE("Duplicate and Empty Template Identifiers Are Refused") {
  const auto value = VoltageTestTemplate::definition();
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {value, value}}}}), invalid_argument);
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {value}, {}, ""}}}), invalid_argument);
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {value}}, {"invalid.suite", {value}}}}), invalid_argument);
  REQUIRE_NOTHROW(Plugin("valid", "1.0.0", {.suites = {{"valid.suite", {value}}}}).describe());
}

TEST_CASE("One Declared Record Is Stored Once and Two Never Share a Name") {
  const auto accepted = AcceptedReading::record();
  const auto described = declare({.records = {accepted, accepted, AcceptedReading::named("Second Reading", "second")}}).describe();
  REQUIRE(described.records.size() == 2);
  REQUIRE(described.records.at(0).identifier == "bench.accepted_reading");
  REQUIRE(described.records.at(0).label == "Unrelated Label");
  REQUIRE(described.records.at(1).identifier == "bench.second");
  REQUIRE_THROWS_WITH(
      declare({.records = {accepted, AcceptedReading::named("Other", "accepted_reading")}}),
      "Declare Record \"Other\" (AcceptedReading): \"Unrelated Label\" (AcceptedReading) Already Uses bench.accepted_reading; "
      "State Another Identifier");
  REQUIRE_THROWS_AS(declare({.records = {AcceptedReading::named("Unnamed", "")}}), invalid_argument);
}

TEST_CASE("Rows Name Their Mistakes Where They Are Declared") {
  REQUIRE_THROWS_WITH(Unlabelled::stream(), "Declare Unlabelled: Label value");
  REQUIRE_THROWS_WITH(Twice::record(), "Declare Twice: List value Once");
  REQUIRE_THROWS_WITH(Partial::record(), "Declare Partial: List Every Member in Its definition(); It Has 2 and Lists 1");
}

TEST_CASE("Observers Feed Plain Fields and Each Stream Once") {
  const auto outlet = Observer::from<OutletObserver>();
  REQUIRE_NOTHROW(declare(
      {.observers = {outlet, Observer::from<OutletObserver>({.streams = {OutletTemperature::named("Second Outlet", "second_outlet")}})}}));
  REQUIRE_THROWS_WITH(declare({.observers = {outlet, Observer::from<FastObserver>()}}),
                      "Declare Observer of outlet_temperature: Feed Each Stream From One Observer");
  REQUIRE_THROWS_WITH(Observer::from<OutletObserver>({.streams = {Gauge::stream()}}),
                      "Declare Observer: List in .streams One Stream of OutletTemperature, in That Order");
  // One Read May Fill Several Streams, Which Take Names of Their Own When They Share a Row.
  const auto inlet = OutletTemperature::named("Inlet", "inlet");
  REQUIRE_NOTHROW(
      declare({.observers = {Observer::from<SupplyObserver>({.streams = {inlet, Gauge::stream(), OutletTemperature::stream()}})}}));
  REQUIRE_THROWS_WITH(declare({.observers = {Observer::from<SupplyObserver>()}}),
                      "Declare Observer of outlet_temperature: Feed Each Stream From One Observer");
  REQUIRE_THROWS_WITH(Observer::from<SupplyObserver>({.streams = {inlet, OutletTemperature::stream()}}),
                      "Declare Observer: List in .streams One Stream of OutletTemperature, Gauge, OutletTemperature, in That Order");
  REQUIRE_THROWS_AS(declare({.observers = {Observer::from<GaugeObserver>()}}), invalid_argument);
}

TEST_CASE("Steps Write the Listed Streams Nothing Feeds") {
  const auto second = Gauge::named("Second Gauge", "second_gauge");
  REQUIRE_NOTHROW(declare({.streams = {OutletTemperature::stream(), Gauge::stream(), second, second, "other.stream"}}));
  REQUIRE_THROWS_WITH(declare({.streams = {Gauge::stream(), OutletTemperature::named("Gauge", "gauge")}}),
                      "Declare Stream bench.gauge: Share One Row Struct Across Templates");
  REQUIRE_THROWS_WITH(declare({.streams = {Sweep::stream()}}), "Declare Stream sweep: Give points One Value per Row, Not a List");
  REQUIRE_THROWS_WITH(declare({.streams = {Gauge::named(" ", "blank")}}), "Declare Stream blank: Give It a Label");
}

TEST_CASE("Parameters Take Their Types and Defaults From the Struct") {
  using Codec = dokime::templates::ParametersCodec<SupplyParameters>;
  const auto declared = Codec::declare();
  REQUIRE(declared.size() == 8);
  REQUIRE(declared[0].metadata().identifier() == "voltage");
  REQUIRE(declared[0].expression().literal().number() == 230.0);
  REQUIRE(declared[0].unit() == "V");
  REQUIRE(declared[0].max() == 300.0);
  REQUIRE_FALSE(declared[1].has_max());
  REQUIRE(declared[1].expression().literal().unsigned_integer() == UINT64_MAX);
  REQUIRE(declared[2].metadata().identifier() == "shift");
  REQUIRE(declared[2].choices(1).integer() == 3);
  REQUIRE(declared[3].expression().literal().boolean());
  REQUIRE(declared[4].expansion().cartesian());
  REQUIRE(declared[4].expression().array().values(1).literal().number() == 100.0);
  REQUIRE(declared[5].element_type() == dokime::VALUE_TYPE_NUMBER);
  REQUIRE(declared[5].expression().literal().list().values(1).number() == 20.0);
  REQUIRE(declared[5].max_items() == 8);
  REQUIRE_FALSE(declared[6].required());
  REQUIRE_FALSE(declared[6].has_expression());
  REQUIRE(declared[7].required());
  REQUIRE_FALSE(declared[7].has_expression());

  // A Case Reads Back Exactly the Values It States, and Refuses One Its Member Cannot Hold.
  google::protobuf::Map<string, dokime::Value> values;
  for (const auto &[name, value] : Codec::write({.offset = 3, .note = "Bench 2", .measured = 1.5}))
    values[name] = value;
  const auto read = Codec::read(values, true);
  REQUIRE(read.samples == UINT64_MAX);
  REQUIRE(read.offset == 3);
  REQUIRE(read.ladder == std::vector<double>{10.0, 20.0});
  REQUIRE(read.note == "Bench 2");
  REQUIRE(read.measured == 1.5);
  values["shift"].set_integer(numeric_limits<int64_t>::max());
  REQUIRE_THROWS_WITH(Codec::read(values, true), "Read Parameter shift: Supply a Value of Its Declared Type");
}

TEST_CASE("Every Kind of Member Counts Towards the Listed Ones") {
  // Each Compiler Must Follow Every Member Type a Row or Parameters Value May Hold.
  STATIC_REQUIRE(dokime::templates::detail::count_members<EveryMember, Record<EveryMember>>() == 11);
  STATIC_REQUIRE(dokime::templates::detail::count_members<SupplyParameters>() == 8);
  STATIC_REQUIRE(dokime::templates::detail::count_members<ProjectParameters>() == 1);
}

TEST_CASE("Parameters Refuse Quiet Mistakes") {
  REQUIRE_THROWS_WITH(dokime::templates::ParametersCodec<Drifting>::declare(),
                      "Declare Parameter Load: Start Its Member at the First Value of sweep");
  REQUIRE_THROWS_WITH(dokime::templates::ParametersCodec<Infinite>::declare(), "Declare Parameter Load: Supply Finite Numbers");
}

TEST_CASE("Primitive Payloads Share One Operation Contract") {
  roundtrip(false);
  roundtrip(true);
  roundtrip(string("a value"));
  roundtrip(numeric_limits<int64_t>::min());
  roundtrip(numeric_limits<int64_t>::max());
  roundtrip(2.125);
  roundtrip(17);
  const auto large_integer = dokime::templates::detail::pack<int64_t>(numeric_limits<int64_t>::max()).SerializeAsString();
  REQUIRE_THROWS_AS(dokime::templates::detail::decode<int>(large_integer), invalid_argument);
  google::protobuf::BoolValue structured;
  structured.set_value(true);
  REQUIRE(dokime::templates::detail::decode<google::protobuf::BoolValue>(structured.SerializeAsString()).value());
  const Plugin plugin("values", "1.0.0",
                      {.operations = {echo<string>("values.echo"), echo<bool>("values.flag"), echo<int64_t>("values.count"),
                                      echo<double>("values.number")}});
  size_t matched = 0;
  for (const auto &operation : plugin.describe().operations)
    if (operation.visibility == Visibility::Public && operation.identifier.starts_with("values.")) {
      REQUIRE(operation.request == operation.response);
      ++matched;
    }
  REQUIRE(matched == 4);
}

TEST_CASE("Operation Policies Encode Every Field and Leave Validation to the Host") {
  const OperationPolicy value{.timeout = seconds(3),
                              .attempt_timeout = seconds(1),
                              .cancellation_timeout = milliseconds(500),
                              .retries = RetryPolicy{.total_attempts = 2, .initial = milliseconds(20), .maximum = milliseconds(80)}};
  const auto policy = dokime::operations::detail::encode_policy(value);
  REQUIRE(policy.timeout().seconds() == 3);
  REQUIRE(policy.attempt_timeout().seconds() == 1);
  REQUIRE(policy.cancellation_timeout().nanos() == 500000000);
  REQUIRE(policy.retries().total_attempts() == 2);
  REQUIRE(policy.retries().initial().nanos() == 20000000);
  REQUIRE(policy.retries().maximum().nanos() == 80000000);
  OperationValue<string, string> echo{.identifier = "policy.echo",
                                      .handler =
                                          [](dokime::operations::Context &, string request) {
                                            return request;
                                          },
                                      .policy = value,
                                      .replay_safe = true};
  REQUIRE_NOTHROW(Plugin("policy", "1.0.0", {.operations = {echo}}).describe());
}

TEST_CASE("No Retry Sends One Attempt Without Overriding Timeouts") {
  const auto policy = dokime::operations::detail::encode_policy(OperationPolicy::no_retry());
  REQUIRE(policy.retries().total_attempts() == 1);
  REQUIRE_FALSE(policy.retries().has_initial());
  REQUIRE_FALSE(policy.has_timeout());
  REQUIRE_FALSE(dokime::operations::detail::encode_policy(OperationPolicy{}).has_retries());
}

TEST_CASE("Typed Settings Preserve Signed Durations and Inclusive Bounds") {
  class ClockSettings : public Settings {
  public:
    using Settings::Settings;
    const duration<double> offset =
        setting("Clock Offset", "offset", duration<double>(-1.25), {.minimum = seconds(-2), .maximum = seconds(0)});
  };
  class RequiredSettings : public Settings {
  public:
    using Settings::Settings;
    const string mode = setting<string>("Mode", "mode", "first", {.choices = {"first", "second"}, .required = true});
  };
  const RequiredSettings required;
  REQUIRE(required.declarations().front().required());
  REQUIRE(required.declarations().front().choices_size() == 2);
  const ClockSettings defaults;
  const auto &declaration = defaults.declarations().front();
  REQUIRE(declaration.default_().duration().seconds() == -1);
  REQUIRE(declaration.default_().duration().nanos() == -250000000);
  REQUIRE(declaration.minimum().duration().seconds() == -2);
  REQUIRE(declaration.maximum().has_duration());
  harmos::SettingValues saved;
  auto *saved_duration = (*saved.mutable_values())["offset"].mutable_duration();
  saved_duration->set_seconds(-1);
  saved_duration->set_nanos(-500000000);
  const ClockSettings snapshot(saved);
  REQUIRE(snapshot.offset.count() == -1.5);
}

TEST_CASE("Author Declares a Project and Runs With a Verified Copy") {
  namespace fs = std::filesystem;
  const auto root = fs::current_path() / dokime::detail::mutation_identity({});
  fs::create_directories(root / "assets");
#ifdef _WIN32
  REQUIRE(_putenv_s("DOKIME_PLUGIN_ROOT", root.string().c_str()) == 0);
  REQUIRE(_putenv_s("LOCALAPPDATA", root.string().c_str()) == 0);
#else
  REQUIRE(setenv("DOKIME_PLUGIN_ROOT", root.c_str(), 1) == 0);
  REQUIRE(setenv("XDG_CACHE_HOME", root.c_str(), 1) == 0);
#endif
  const auto describe = [&](const string &shipped) {
    ProjectParameters::shipped = shipped;
    return Plugin("inputs", "1.0.0", {.suites = {{"inputs.suite", {Template::from<ProjectTestTemplate>()}}}}).describe();
  };
  for (const auto name : {"assets/project.xml", "assets/../private.xml", "/private.xml", "assets\\project.xml", "private.xml"}) {
    try {
      describe(name);
      FAIL("Invalid Default Was Accepted");
    } catch (const invalid_argument &error) {
      REQUIRE(string(error.what()).find("Parameter project") != string::npos);
      REQUIRE(string(error.what()).find(name) != string::npos);
    }
  }
  const string bytes = "<project/>";
  std::ofstream(root / "assets/project.XML") << bytes;
  const auto declarations = describe("assets/project.XML");
  REQUIRE(dokime::detail::media_type("project.XML") == "application/xml");
  REQUIRE(std::any_of(declarations.operations.begin(), declarations.operations.end(), [](const auto &op) {
    return op.identifier == "inputs.inputs.read" && op.visibility == Visibility::Protected &&
           op.request == "dokime.plugin.v1.FilesReadRequest";
  }));
  dokime::FileValue input;
  input.set_name("project.XML");
  input.set_sha256(harmos::plugin::detail::sha256(bytes));
  input.set_size_bytes(bytes.size());
  input.mutable_file()->set_length(bytes.size());
  input.mutable_file()->set_sha256(input.sha256());
  input.set_source(dokime::model::v1::FILE_SOURCE_DEFAULT);
  using Codec = dokime::templates::ParametersCodec<ProjectParameters>;
  // The Declared Default Stays the Host's to Resolve; a File Opens Only Once an Execution Holds It.
  REQUIRE(Codec::write({}).empty());
  google::protobuf::Map<string, dokime::Value> values;
  *values["project"].mutable_file() = input;
  const auto file = Codec::read(values, false).project;
  REQUIRE(file.value().SerializeAsString() == input.SerializeAsString());
  REQUIRE_THROWS_AS(file.path(), std::logic_error);
  const auto path = root / "dokime/inputs" / file.digest() / file.name();
  REQUIRE_THROWS_AS(dokime::detail::download_input(input,
                                                   [](auto) {
                                                     return "!project/>";
                                                   }),
                    std::runtime_error);
  REQUIRE_FALSE(fs::exists(path));
  std::barrier ready(2);
  auto download = [&] {
    dokime::detail::download_input(input, [&](auto) {
      ready.arrive_and_wait();
      return bytes;
    });
  };
  auto concurrent = std::async(std::launch::async, download);
  download();
  concurrent.get();
  REQUIRE(std::distance(fs::directory_iterator(path.parent_path()), fs::directory_iterator{}) == 1);
  fs::permissions(path, fs::perms::owner_write, fs::perm_options::add);
  std::ofstream(path) << "!project/>";
  fs::permissions(path, fs::perms::owner_read);
  dokime::detail::download_input(input, [&](auto offset) {
    return bytes.substr(offset, 3);
  });
  REQUIRE(Codec::read(values, true).project.path() == path);
  REQUIRE((fs::status(path).permissions() & fs::perms::owner_write) == fs::perms::none);
  dokime::detail::download_input(input, {});
  fs::permissions(path, fs::perms::owner_write, fs::perm_options::add);
  fs::remove_all(root);
}

/* === Private Functions === */

/* === Entry Point === */
