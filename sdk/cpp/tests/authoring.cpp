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

using dokime::Plugin;
using dokime::PromptDefinitions;
using dokime::RecordContracts;
using dokime::Suite;
using dokime::Suites;
using dokime::operations::OperationPolicy;
using dokime::operations::OperationValue;
using dokime::operations::RetryPolicy;
using dokime::operations::Settings;
using dokime::operations::Visibility;
using dokime::templates::Case;
using dokime::templates::Context;
using dokime::templates::Criterion;
using dokime::templates::Observer;
using dokime::templates::PromptDeclaration;
using dokime::templates::Record;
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
class HTTPAccuracyTestTemplate : public dokime::templates::TestTemplate {
public:
  inline static const Record<bool> accepted_reading{"accepted_reading", "Unrelated Label"};
  inline static const PromptDeclaration question{"operator_choice", "Proceed?", {"Yes", "No"}};
  inline static const Stream<double> temperature{"outlet_temperature", "Unrelated Temperature Label"};
  void readVoltage(Context &) {}
  bool readingOK(Context &) {
    return true;
  }
  static Template definition() {
    auto read = Step::method<&HTTPAccuracyTestTemplate::readVoltage>(
        "Completely Different Label",
        {.policy = OperationPolicy{.retries = RetryPolicy{.total_attempts = 3, .initial = milliseconds(100)}}, .replay_safe = true});
    auto ok = Criterion::method<&HTTPAccuracyTestTemplate::readingOK>("Another Label");
    Observer<double> observer{temperature,
                              [](Context &) {
                                return 20.0;
                              },
                              {},
                              {},
                              {}};
    observer.interval.set_seconds(1);
    return Template::from<HTTPAccuracyTestTemplate>(
        {}, {.steps = {read}, .criteria = {ok}, .records = {accepted_reading}, .streams = {observer}, .prompts = {question}});
  }
};
class VoltageTestTemplate : public dokime::templates::TestTemplate {
public:
  inline static const Record<int64_t> reading{"reading", "Reading", "exact"};
  void read_voltage(Context &) {}
  static Template definition() {
    auto read = Step::method<&VoltageTestTemplate::read_voltage>("Read", {.identifier = "take"});
    return Template::from<VoltageTestTemplate>({}, {.steps = {read}, .records = {reading}});
  }
};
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
  REQUIRE(value.records.at(0).identifier == "example.accuracy.http_accuracy.accepted_reading");
}

TEST_CASE("Plugin Metadata Requires a Label and Derives It Only When Absent") {
  auto plugin = Plugin::from<ExamplePlugin>("1.0.0", {}, "meter");
  const Plugin moved(std::move(plugin));
  REQUIRE(moved.describe().label == "Example");
  REQUIRE(Plugin("power_meter", "1.0.0").describe().label == "Power Meter");
  REQUIRE(Plugin::from<ExamplePlugin>("1.0.0", {.label = "Bench Meter"}).describe().label == "Bench Meter");
  REQUIRE_THROWS_WITH(Plugin("meter", "1.0.0", {.label = " "}), "Declare Plugin meter: Give It a Label");
}

TEST_CASE("Both Template Documents Qualify Streams and Preserve Section and Card Identifiers") {
  using namespace dokime::documents;
  const TimeSeries plot{.id = "temperature", .y = {Trace{.y = dokime::authoring::field("outlet_temperature", "value")}}};
  const Section section{.id = "measurements", .cards = {plot}};
  const dokime::Document report = Document{.label = "Report", .sections = {section}};
  auto value = Template::from<HTTPAccuracyTestTemplate>({}, {.execution_document = report, .cycle_document = report});
  dokime::TestCaseTemplate definition;
  dokime::templates::detail::bind_documents(value, definition, {{"outlet_temperature", "example.outlet_temperature"}});
  for (const auto *document : {&definition.execution_document(), &definition.cycle_document()}) {
    REQUIRE(document->sections_size() == 1);
    const auto &measurements = document->sections(0);
    REQUIRE(measurements.metadata().identifier() == "measurements");
    REQUIRE(measurements.cards(0).metadata().identifier() == "temperature");
    REQUIRE(measurements.cards(0).plot().traces(0).y().stream().identifier() == "example.outlet_temperature");
  }
}

TEST_CASE("Member Spelling Variants Produce the Same Operation Identity") {
  for (const auto &name : {"ReadVoltage", "readVoltage", "read_voltage"}) {
    Template value("VoltageTestTemplate");
    value.steps.push_back(Step(name, "Unrelated Label", [](Context &) {
    }));
    const Plugin plugin("names", "1.0.0", {.suites = {{"names.accuracy", {value}}}});
    REQUIRE(plugin.describe().suites.at(0).templates.at(0).steps.at(0).identifier == "names.accuracy.voltage.read_voltage");
  }
}

TEST_CASE("Structured Prompts Keep Fields Actions and Independent Template Bindings") {
  REQUIRE_THROWS_AS(PromptDeclaration("question", "Proceed?", {"Yes", "Yes"}), invalid_argument);
  dokime::Prompt definition;
  auto *field = definition.add_fields();
  field->mutable_metadata()->set_identifier("reading");
  field->set_type(dokime::VALUE_TYPE_NUMBER);
  field->set_required(true);
  definition.add_actions()->set_identifier("save");
  const PromptDeclaration question("question", definition);
  definition.clear_fields();
  Template local("ReadingTestTemplate");
  local.prompts.push_back(question);
  const Plugin first("one", "1.0.0", {.suites = {{"one.accuracy", {local}}}});
  const Plugin second("two", "1.0.0", {.suites = {{"two.production", {local}}}});
  const auto first_prompts = first.describe().prompts;
  const auto second_prompts = second.describe().prompts;
  const auto &bound = first_prompts.at(0);
  REQUIRE(bound.metadata().identifier() == "one.accuracy.reading.question");
  REQUIRE(bound.fields(0).required());
  REQUIRE(bound.fields(0).metadata().identifier() == "reading");
  REQUIRE(bound.actions(0).identifier() == "save");
  REQUIRE(second_prompts.at(0).metadata().identifier() == "two.production.reading.question");
  REQUIRE(question.value.metadata().identifier().empty());
}

TEST_CASE("Grouped Templates Bind Independently and Explicit Identifiers Win") {
  const auto local = VoltageTestTemplate::definition();
  const Plugin first("one", "1.0.0", {.suites = {{"one.accuracy", {local}}}});
  const Plugin second("two", "1.0.0", {.suites = {{"two.production", {local}}}});
  const auto first_suites = first.describe().suites;
  REQUIRE(first_suites.at(0).templates.at(0).identifier == "one.accuracy.voltage");
  REQUIRE(first_suites.at(0).templates.at(0).steps.at(0).identifier == "one.accuracy.voltage.take");
  REQUIRE(first.describe().records.at(0).identifier == "one.accuracy.voltage.exact");
  REQUIRE(second.describe().records.at(0).identifier == "two.production.voltage.exact");
  REQUIRE_FALSE(local.identifier.has_value());
  REQUIRE(VoltageTestTemplate::reading.identifier == "exact");
}

TEST_CASE("Duplicate Empty and Lifecycle Declaration Collisions Are Refused") {
  Template repeated("Repeated");
  repeated.records = {Record<bool>("first", {}, "same"), Record<string>("second", {}, "same")};
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {repeated}}}}), invalid_argument);
  Template empty("Empty");
  empty.records = {Record<int64_t>("reading", {}, "")};
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {empty}}}}), invalid_argument);
  Template cross_kind("CrossKind");
  cross_kind.records = {Record<bool>("reading", {}, "measure")};
  cross_kind.steps.push_back(Step("measure", "Measure", [](Context &) {
  }));
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {cross_kind}}}}), invalid_argument);
  Template lifecycle("Lifecycle");
  lifecycle.records = {Record<bool>("cleanup")};
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {lifecycle}}}}), invalid_argument);
  const auto value = VoltageTestTemplate::definition();
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {value, value}}}}), invalid_argument);
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {value}, {}, ""}}}), invalid_argument);
  REQUIRE_THROWS_AS(Plugin("invalid", "1.0.0", {.suites = {{"invalid.suite", {value}}, {"invalid.suite", {value}}}}), invalid_argument);
  REQUIRE_NOTHROW(Plugin("valid", "1.0.0", {.suites = {{"valid.suite", {value}}}}).describe());
}

TEST_CASE("Primitive Payloads Share Record and Operation Contracts") {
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
  Template value("ValuesTestTemplate");
  value.records = {Record<string>("text"), Record<bool>("flag"), Record<int64_t>("count"), Record<double>("number")};
  const Plugin plugin("values", "1.0.0",
                      {.suites = {{"values.values", {value}}},
                       .operations = {echo<string>("values.echo"), echo<bool>("values.flag"), echo<int64_t>("values.count"),
                                      echo<double>("values.number")}});
  const auto declarations = plugin.describe();
  const auto &contracts = declarations.records;
  size_t matched = 0;
  for (const auto &operation : declarations.operations) {
    if (operation.visibility != Visibility::Public)
      continue;
    for (const auto &record : contracts) {
      if (record.message != operation.request)
        continue;
      REQUIRE(operation.response == record.message);
      ++matched;
    }
  }
  REQUIRE(matched == 4);
}

TEST_CASE("Materialized Instances Share Qualification and Refuse Undeclared Handlers") {
  const auto step = Step("ReadVoltage", "Read", [](Context &) {
  });
  const auto criterion = Criterion("AcceptVoltage", "Accept", [](Context &) {
    return true;
  });
  auto bindings = make_shared<dokime::templates::detail::Bindings>();
  bindings->template_id = "one.accuracy.voltage";
  bindings->identifiers.emplace(step.key, "one.accuracy.voltage.read_voltage");
  bindings->identifiers.emplace(criterion.key, "one.accuracy.voltage.accept_voltage");
  Case value(bindings, {step}, {criterion});
  value.step(step, "First Read", "read_1");
  value.step(step, "Second Read", "read_2");
  value.criterion(criterion, "Accept", "accept_1");
  REQUIRE(value.message.steps(0).metadata().identifier() == "one.accuracy.voltage.read_1");
  REQUIRE(value.message.steps(1).metadata().identifier() == "one.accuracy.voltage.read_2");
  REQUIRE(value.message.steps(1).operation() == "one.accuracy.voltage.read_voltage");
  REQUIRE(value.message.criteria(0).metadata().identifier() == "one.accuracy.voltage.accept_1");
  REQUIRE_THROWS_AS(value.step(step, "Repeated", "read_2"), invalid_argument);
  REQUIRE_THROWS_AS(value.step(step, "Empty", ""), invalid_argument);
  REQUIRE_THROWS_AS(value.step(Step("Other", "Other",
                                    [](Context &) {
                                    }),
                               "Other"),
                    invalid_argument);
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
    const duration<double> offset = setting<duration<double>>("offset", "Clock Offset", duration<double>(-1.25), seconds(-2), seconds(0));
  };
  class RequiredSettings : public Settings {
  public:
    using Settings::Settings;
    const string mode = setting<string>("mode", "Mode", "first", {}, {}, "", {"first", "second"}, true);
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

TEST_CASE("Plugin Records Share One Contract Across Templates and Observers") {
  const Record<bool> event("event", "Event");
  const OperationValue<bool, bool> write{.identifier = "events.write",
                                         .handler = [event](dokime::operations::Context &context, bool value) {
                                           context.record(event, value);
                                           return value;
                                         }};
  const Plugin plugin("events", "1.0.0", {.records = {event}, .operations = {write}});
  const auto description = plugin.describe();
  REQUIRE(description.records.size() == 1);
  REQUIRE(description.records.front().identifier == "events.event");
  REQUIRE_THROWS_AS(Plugin("events", "1.0.0", {.records = {event, event}}), invalid_argument);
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
  Template item("Project");
  dokime::authoring::FileParameter project{.id = "project", .label = "Project File", .media_types = {"application/xml"}};
  item.parameters = {project};
  REQUIRE(item.parameters.front().required());
  project.required = false;
  item.parameters = {project};
  REQUIRE_FALSE(item.parameters.front().required());
  const auto describe = [&] {
    return Plugin("inputs", "1.0.0", {.suites = {{"inputs.suite", {item}}}}).describe();
  };
  auto declarations = describe();
  for (const auto &op : declarations.operations)
    REQUIRE(op.identifier != "inputs.inputs.read");
  for (const auto name : {"assets/project.xml", "assets/../private.xml", "/private.xml", "assets\\project.xml", "private.xml"}) {
    project.default_value = name;
    item.parameters = {project};
    try {
      describe();
      FAIL("Invalid Default Was Accepted");
    } catch (const invalid_argument &error) {
      REQUIRE(string(error.what()).find("Parameter project") != string::npos);
      REQUIRE(string(error.what()).find(name) != string::npos);
    }
  }
  const string bytes = "<project/>";
  std::ofstream(root / "assets/project.XML") << bytes;
  project.default_value = "assets/project.XML";
  item.parameters = {project};
  declarations = describe();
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
  Case planned({}, {}, {});
  (*planned.message.mutable_parameters())["project"].mutable_file()->CopyFrom(input);
  REQUIRE_FALSE(planned.file("optional"));
  const auto file = planned.file("project");
  REQUIRE(file->value().SerializeAsString() == input.SerializeAsString());
  REQUIRE_THROWS_AS(file->path(), std::logic_error);

  const auto path = root / "dokime/inputs" / file->digest() / file->name();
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
  REQUIRE((fs::status(path).permissions() & fs::perms::owner_write) == fs::perms::none);
  dokime::detail::download_input(input, {});
  fs::permissions(path, fs::perms::owner_write, fs::perm_options::add);
  fs::remove_all(root);
}

/* === Private Functions === */

/* === Entry Point === */
