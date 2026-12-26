/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
#include <atomic>
#include <future>

// Third Party Imports
#include <catch2/catch_test_macros.hpp>
#include <catch2/matchers/catch_matchers.hpp>

// Local Imports
#include "dokime/client.hpp"
#include "dokime/host/v1/cases.grpc.pb.h"
#include "dokime/host/v1/cycles.grpc.pb.h"
#include "dokime/host/v1/evidence/records.grpc.pb.h"
#include "dokime/host/v1/evidence/samples.grpc.pb.h"
#include "dokime/host/v1/executions.grpc.pb.h"
#include "dokime/host/v1/executions/progress.grpc.pb.h"
#include "dokime/host/v1/executions/schemas.grpc.pb.h"
#include "dokime/host/v1/plugins.grpc.pb.h"
#include "dokime/host/v1/prompts.grpc.pb.h"
#include "dokime/host/v1/prompts/answers.grpc.pb.h"

using dokime::host::v1::PluginsCreateRequest;
using grpc::ServerBuilder;
using grpc::ServerContext;
using grpc::ServerWriter;
using grpc::Status;
using grpc::StatusCode;
using harmos::OperationError;
using harmos::host::v1::PLUGIN_STATE_CONNECTING;
using harmos::host::v1::PLUGIN_STATE_READY;
using harmos::host::v1::PluginEntry;
using harmos::host::v1::PluginsCreateResponse;
using harmos::host::v1::PluginsDeleteRequest;
using harmos::host::v1::PluginsDeleteResponse;
using harmos::host::v1::PluginsGetRequest;
using harmos::host::v1::PluginsGetResponse;
using harmos::host::v1::PluginsWatchRequest;
using harmos::host::v1::PluginsWatchResponse;
using harmos::model::Failure;
using std::string;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace {
struct Confirmation : dokime::templates::Record<Confirmation> {
  bool value = false;
  static dokime::templates::Row definition() {
    return {.label = "Confirmation", .fields = {dokime::templates::Field::of<&Confirmation::value>("Confirmed")}, .package = "example"};
  }
};
class CaptureTestTemplate : public dokime::templates::TestTemplate {
public:
  void confirm(dokime::templates::Context &) {}
  static dokime::templates::Template definition() {
    return dokime::templates::Template::from<CaptureTestTemplate>(
        {}, {.steps = {dokime::templates::Step::method<&CaptureTestTemplate::confirm>("Confirm")}});
  }
};
class CaptureSuite : public dokime::Suite {
public:
  static dokime::Suite definition() {
    return dokime::Suite::from<CaptureSuite>({}, {.templates = {CaptureTestTemplate::definition()}});
  }
};
struct Ready : dokime::templates::Stream<Ready> {
  bool value = false;
  static dokime::templates::Row definition() {
    return {
        .label = "Ready", .identifier = "samples", .fields = {dokime::templates::Field::of<&Ready::value>("Ready")}, .package = "example"};
  }
};
class CasesService final : public dokime::host::v1::Cases::Service {
public:
  dokime::host::v1::CasesCreateRequest created;
  Status Create(ServerContext *, const dokime::host::v1::CasesCreateRequest *request,
                dokime::host::v1::CasesCreateResponse *response) override {
    created = *request;
    auto *value = response->add_cases();
    value->set_case_id("case");
    value->set_suite_id(request->plan().selections(0).suite_id());
    value->set_template_id(request->plan().selections(0).template_id());
    value->mutable_metadata()->set_label("Confirmation");
    return Status::OK;
  }
  Status Get(ServerContext *context, const dokime::host::v1::CasesGetRequest *request,
             dokime::host::v1::CasesGetResponse *response) override {
    if (request->name() == "missing") {
      Failure failure;
      failure.set_classification(harmos::CLASSIFICATION_REFUSED);
      failure.set_code("case_absent");
      failure.set_operation("cases.get");
      failure.set_message("Case Is Missing");
      failure.set_action("Materialize a Case Before Reading It");
      failure.mutable_cause()->set_code("selection_absent");
      (*failure.mutable_details())["case"] = request->name();
      failure.set_diagnostics("test-diagnostics");
      failure.mutable_retry()->set_retryable(true);
      failure.mutable_retry()->set_attempts(2);
      failure.mutable_retry()->set_max_attempts(3);
      context->AddTrailingMetadata("grpc-status-details-bin", failure.SerializeAsString());
      return {StatusCode::FAILED_PRECONDITION, "Case Is Missing"};
    }
    auto *value = response->mutable_value()->mutable_summary();
    value->set_case_id(request->name());
    value->set_suite_id("capture");
    value->set_template_id("example.capture.confirmation");
    response->mutable_resolved_at()->add_positions()->set_sequence(7);
    return Status::OK;
  }
  Status Parameters(ServerContext *, const dokime::host::v1::CasesParametersRequest *request,
                    dokime::host::v1::CasesParametersResponse *response) override {
    if (request->at().positions(0).sequence() != 7)
      return {StatusCode::INVALID_ARGUMENT, "Retain Case Cut"};
    auto *value = response->add_parameters();
    value->set_name("limit");
    value->mutable_value()->set_unsigned_integer(UINT64_MAX);
    return Status::OK;
  }
};
class CyclesService final : public dokime::host::v1::Cycles::Service {
public:
  bool drift = false;
  bool repeat = false;
  dokime::host::v1::CyclesCreateRequest created;
  Status Create(ServerContext *, const dokime::host::v1::CyclesCreateRequest *request,
                dokime::host::v1::CyclesCreateResponse *response) override {
    created = *request;
    auto *value = response->mutable_cycle();
    value->set_cycle_id("cycle");
    *value->mutable_metadata() = request->metadata();
    return Status::OK;
  }
  Status List(ServerContext *, const dokime::host::v1::CyclesListRequest *request,
              dokime::host::v1::CyclesListResponse *response) override {
    const bool first = request->page().page_token().empty();
    if (!first && request->at().positions(0).sequence() != 9)
      return {StatusCode::INVALID_ARGUMENT, "Retain Cycle Cut"};
    response->mutable_resolved_at()->add_positions()->set_sequence(!first && drift ? 10 : 9);
    response->add_cycles()->set_cycle_id(first ? "first" : "second");
    response->set_next_page_token(first || repeat ? "next" : "");
    return Status::OK;
  }
  Status Seal(ServerContext *, const dokime::host::v1::CyclesSealRequest *request,
              dokime::host::v1::CyclesSealResponse *response) override {
    response->set_seal("retained-seal");
    response->mutable_cycle()->set_cycle_id(request->name());
    response->mutable_cycle()->set_sealed(true);
    return Status::OK;
  }
};
class ExecutionsService final : public dokime::host::v1::Executions::Service {
public:
  std::atomic<int> starts = 0;
  std::atomic<int> stops = 0;
  std::promise<void> stopped;
  bool wrong_case = false;
  bool refuse_start = false;
  dokime::host::v1::ExecutionDetail value;
  dokime::host::v1::ExecutionsCreateRequest created;
  string started_by;
  Status Create(ServerContext *, const dokime::host::v1::ExecutionsCreateRequest *request,
                dokime::host::v1::ExecutionsCreateResponse *response) override {
    created = *request;
    value.set_cycle_id(request->parent());
    value.mutable_summary()->set_execution_id(request->executions(0).execution_id());
    value.mutable_summary()->set_case_id(wrong_case ? "wrong" : request->executions(0).case_id());
    value.mutable_admitted_suite()->set_identifier("example.capture");
    value.mutable_admitted_template()->set_identifier("example.capture.confirmation");
    value.mutable_origin()->mutable_plugin_run()->set_plugin("example");
    value.mutable_origin()->mutable_plugin_run()->set_template_("example.capture.confirmation");
    auto *test_case = value.mutable_origin()->mutable_plugin_run()->mutable_test_case();
    test_case->add_streams("example.samples");
    if (test_case->steps().empty())
      test_case->add_steps()->mutable_metadata()->set_identifier("example.capture.confirmation.channel_2");
    *response->add_executions() = value;
    return Status::OK;
  }
  Status Get(ServerContext *, const dokime::host::v1::ExecutionsGetRequest *, dokime::host::v1::ExecutionsGetResponse *response) override {
    *response->mutable_execution() = value;
    return Status::OK;
  }
  Status Start(ServerContext *, const dokime::host::v1::ExecutionsStartRequest *request,
               dokime::host::v1::ExecutionsStartResponse *response) override {
    if (refuse_start)
      return {StatusCode::FAILED_PRECONDITION, "Resolve Execution Admission Before Starting"};
    if (request->mode() != dokime::host::v1::EXECUTION_MODE_AUTOMATIC)
      return {StatusCode::INVALID_ARGUMENT, "Select Automatic Mode"};
    started_by = request->operator_();
    ++starts;
    *response->mutable_execution() = value;
    return Status::OK;
  }
  Status Stop(ServerContext *, const dokime::host::v1::ExecutionsStopRequest *,
              dokime::host::v1::ExecutionsStopResponse *response) override {
    if (++stops == 1)
      stopped.set_value();
    *response->mutable_execution() = value;
    return Status::OK;
  }
  Status Seal(ServerContext *, const dokime::host::v1::ExecutionsSealRequest *,
              dokime::host::v1::ExecutionsSealResponse *response) override {
    response->mutable_outcome()->mutable_evaluated()->set_status(dokime::host::v1::RESULT_STATUS_PASSED);
    *value.mutable_summary()->mutable_outcome() = response->outcome();
    return Status::OK;
  }
};
class ProgressService final : public dokime::host::v1::executions::Progress::Service {
public:
  bool terminal = true;
  // The Next Watch Ends at the Host's Time Limit.
  std::atomic<bool> limited = false;
  // The Execution Ends Once This Is Ready, or at Once Without It.
  std::shared_future<void> until;
  Status Watch(ServerContext *, const dokime::host::v1::executions::ProgressWatchRequest *,
               ServerWriter<dokime::host::v1::executions::ProgressWatchResponse> *writer) override {
    dokime::host::v1::executions::ProgressWatchResponse frame;
    frame.set_phase("Stepping");
    writer->Write(frame);
    if (limited.exchange(false))
      return {StatusCode::DEADLINE_EXCEEDED, "Watch Fixture: Reached Its Time Limit"};
    if (until.valid())
      until.wait();
    if (terminal) {
      frame.set_phase("Finished");
      frame.set_sealed(true);
      writer->Write(frame);
    }
    return Status::OK;
  }
};
class SchemasService final : public dokime::host::v1::executions::Schemas::Service {
public:
  std::atomic<int> reads = 0;
  google::protobuf::FileDescriptorSet types;
  dokime::host::v1::FrozenSchemas bindings;
  SchemasService() {
    Confirmation::record().shape->row->file()->CopyTo(types.add_file());
    Ready::stream().shape->row->file()->CopyTo(types.add_file());
    bindings.set_digest(harmos::plugin::detail::sha256(types.SerializeAsString()));
    auto *record = bindings.add_records();
    record->set_record_type("example.confirmation");
    record->set_message_name("example.Confirmation");
    auto *stream = bindings.add_streams();
    stream->set_stream("example.samples");
    stream->set_message_name("example.Ready");
  }
  Status Get(ServerContext *, const dokime::host::v1::executions::SchemasGetRequest *,
             dokime::host::v1::executions::SchemasGetResponse *response) override {
    ++reads;
    response->set_digest(bindings.digest());
    *response->mutable_types() = types;
    *response->mutable_records() = bindings.records();
    *response->mutable_streams() = bindings.streams();
    response->mutable_resolved_at()->set_sequence(1);
    return Status::OK;
  }
};
class RecordsService final : public dokime::host::v1::evidence::Records::Service {
public:
  string execution;
  bool outside = false;
  string step;
  Status List(ServerContext *, const dokime::host::v1::evidence::RecordsListRequest *request,
              dokime::host::v1::evidence::RecordsListResponse *response) override {
    if (request->selection().scope().execution_id() != execution)
      return {StatusCode::INVALID_ARGUMENT, "Select Bound Execution"};
    if (request->has_at() && request->at().positions(0).sequence() != 11)
      return {StatusCode::INVALID_ARGUMENT, "Retain Evidence Cut"};
    step = request->selection().scope().step_id();
    response->mutable_resolved_at()->add_positions()->set_sequence(11);
    response->set_count(2);
    auto *record = response->add_records();
    record->set_record_id("record");
    record->set_record_type(request->record_type());
    record->mutable_scope()->set_execution_id(outside ? "other" : execution);
    google::protobuf::BoolValue value;
    value.set_value(true);
    record->set_payload(value.SerializeAsString());
    *response->mutable_last() = *record;
    if (request->page().page_token().empty())
      response->set_next_page_token("next");
    return Status::OK;
  }
};
class SamplesService final : public dokime::host::v1::evidence::Samples::Service {
public:
  string execution;
  Status List(ServerContext *, const dokime::host::v1::evidence::SamplesListRequest *request,
              dokime::host::v1::evidence::SamplesListResponse *response) override {
    if (request->scope().execution_id() != execution || request->streams_size() != 1)
      return {StatusCode::INVALID_ARGUMENT, "Select Bound Stream"};
    if (request->has_at() && request->at().positions(0).sequence() != 11)
      return {StatusCode::INVALID_ARGUMENT, "Retain Evidence Cut"};
    response->mutable_resolved_at()->add_positions()->set_sequence(11);
    auto *sample = response->add_samples();
    sample->set_sample_id("sample");
    sample->set_stream(request->streams(0));
    sample->mutable_scope()->set_execution_id(execution);
    google::protobuf::BoolValue value;
    value.set_value(true);
    sample->set_payload(value.SerializeAsString());
    if (request->page().page_token().empty() && !request->latest())
      response->set_next_page_token("next");
    return Status::OK;
  }
  Status Count(ServerContext *, const dokime::host::v1::evidence::SamplesCountRequest *request,
               dokime::host::v1::evidence::SamplesCountResponse *response) override {
    if (request->execution() != execution || request->stream() != "example.samples")
      return {StatusCode::INVALID_ARGUMENT, "Count the Bound Stream"};
    response->set_count(2);
    return Status::OK;
  }
};
class PromptsService final : public dokime::host::v1::Prompts::Service {
public:
  // The Next Watch Ends at the Host's Time Limit Before It Shows a Prompt.
  std::atomic<bool> limited = false;
  Status Watch(ServerContext *context, const dokime::host::v1::PromptsWatchRequest *,
               ServerWriter<dokime::host::v1::PromptsWatchResponse> *writer) override {
    if (limited.exchange(false))
      return {StatusCode::DEADLINE_EXCEEDED, "Watch Fixture: Reached Its Time Limit"};
    dokime::host::v1::PromptsWatchResponse frame;
    auto *prompt = frame.add_prompts()->mutable_prompt();
    prompt->set_prompt_id("question");
    prompt->mutable_scope()->set_execution_id("execution");
    prompt->mutable_definition()->set_message("Continue?");
    prompt->mutable_definition()->add_choices("Yes");
    writer->Write(frame);
    writer->Write(frame);
    while (!context->IsCancelled())
      std::this_thread::sleep_for(std::chrono::milliseconds(1));
    return Status::CANCELLED;
  }
};
class AnswersService final : public dokime::host::v1::prompts::Answers::Service {
public:
  std::promise<void> answered;
  std::atomic<int> count = 0;
  Status Create(ServerContext *, const dokime::host::v1::prompts::AnswersCreateRequest *request,
                dokime::host::v1::prompts::AnswersCreateResponse *) override {
    if (request->parent() != "question" || request->choice() != "Yes" || !request->accepted())
      return {StatusCode::INVALID_ARGUMENT, "Answer the Bound Question"};
    if (++count == 1)
      answered.set_value();
    return Status::OK;
  }
};
class PluginsService final : public dokime::host::v1::Plugins::Service {
public:
  PluginsCreateRequest created;
  PluginsDeleteRequest deleted;
  PluginEntry entry;
  Status Create(ServerContext *, const PluginsCreateRequest *request, PluginsCreateResponse *response) override {
    created = *request;
    entry.set_name(request->name());
    entry.set_revision("created");
    *entry.mutable_placement() = request->placement();
    *entry.mutable_value() = request->value();
    entry.mutable_description()->set_id(request->name());
    entry.mutable_description()->set_version("1.0.0");
    entry.set_state(PLUGIN_STATE_CONNECTING);
    *response->mutable_entry() = entry;
    return Status::OK;
  }
  Status Watch(ServerContext *, const PluginsWatchRequest *request, ServerWriter<PluginsWatchResponse> *writer) override {
    if (request->name() != entry.name())
      return {StatusCode::INVALID_ARGUMENT, "Watch Plugin: Select the Registered Entry"};
    entry.set_state(PLUGIN_STATE_READY);
    entry.set_revision("ready");
    PluginsWatchResponse frame;
    *frame.mutable_snapshot()->add_entries() = entry;
    writer->Write(frame);
    return Status::OK;
  }
  Status Get(ServerContext *, const PluginsGetRequest *request, PluginsGetResponse *response) override {
    if (request->name() != entry.name())
      return {StatusCode::NOT_FOUND, "Get Plugin: Register the Entry First"};
    *response->mutable_entry() = entry;
    return Status::OK;
  }
  Status Delete(ServerContext *, const PluginsDeleteRequest *request, PluginsDeleteResponse *) override {
    if (request->name() != entry.name() || request->expected_revision() != entry.revision())
      return {StatusCode::FAILED_PRECONDITION, "Delete Plugin: Read the Current Entry Revision"};
    deleted = *request;
    entry.Clear();
    return Status::OK;
  }
};
class Host {
public:
  CasesService cases;
  CyclesService cycles;
  ExecutionsService executions;
  ProgressService progress;
  SchemasService schemas;
  RecordsService records;
  SamplesService samples;
  PromptsService prompts;
  AnswersService answers;
  PluginsService plugins;
  std::unique_ptr<grpc::Server> server;
  string endpoint;
  Host() {
    ServerBuilder builder;
    int port = 0;
    builder.AddListeningPort("127.0.0.1:0", grpc::InsecureServerCredentials(), &port);
    builder.RegisterService(&cases);
    builder.RegisterService(&cycles);
    builder.RegisterService(&executions);
    builder.RegisterService(&progress);
    builder.RegisterService(&schemas);
    builder.RegisterService(&records);
    builder.RegisterService(&samples);
    builder.RegisterService(&prompts);
    builder.RegisterService(&answers);
    builder.RegisterService(&plugins);
    *executions.value.mutable_schemas() = schemas.bindings;
    server = builder.BuildAndStart();
    if (!server)
      throw std::runtime_error("Start Test Host: Open Its Listener");
    endpoint = "http://127.0.0.1:" + std::to_string(port);
  }
  ~Host() {
    server->Shutdown();
  }
};
} // namespace

/* === Templates === */

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */

TEST_CASE("Plugin Handles Register Watch Read and Delete Product Entries") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  auto registered = client.plugins().register_plugin(dokime::Plugin("example", "1.0.0"), "127.0.0.1:0");
  REQUIRE(host.plugins.created.name() == "example");
  REQUIRE(host.plugins.created.placement().remote().url().starts_with("http://127.0.0.1:"));
  REQUIRE(host.plugins.created.value().enabled());
  REQUIRE_FALSE(host.plugins.created.has_origin());
  REQUIRE(registered.identifier() == "example");
  REQUIRE(registered.label() == "example");
  REQUIRE(registered.version() == "1.0.0");
  REQUIRE(registered.state() == "Ready");
  REQUIRE(client.plugins().get("example").state() == "Ready");
  registered.unregister();
  REQUIRE(host.plugins.deleted.name() == "example");
  REQUIRE(host.plugins.deleted.expected_revision() == "ready");
  registered.unregister();
  client.close();
}

TEST_CASE("Bound Handles Create Cases, Run Lazily and Seal") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  settings.operator_name = "Ada";
  auto client = dokime::connect(settings);
  auto cycle = client.cycle("Capture", "cycle-request");
  harmos::FileReference reference;
  reference.set_sha256(string(32, 'a'));
  reference.set_length(42);
  const auto project = dokime::File::uploaded("project.xml", reference);
  const auto cases = client.cases().create("example.capture.confirmation", "example", "example.capture",
                                           {{{"limit", dokime::Scalar{UINT64_MAX}}, {"project", dokime::Scalar{project}}}}, "case-request");
  REQUIRE(cases.size() == 1);
  REQUIRE(host.cycles.created.operator_() == "Ada");
  REQUIRE(host.cycles.created.origins().empty());
  REQUIRE_FALSE(host.cycles.created.continue_automatically());
  REQUIRE(host.cases.created.plan().selections(0).parameters(0).value().values(0).unsigned_integer() == UINT64_MAX);
  const auto &file = host.cases.created.plan().selections(0).parameters(1).value().values(0).file();
  REQUIRE(file.name() == "project.xml");
  REQUIRE(file.file().SerializeAsString() == reference.SerializeAsString());
  auto test_case = client.cases().get(cases.front().identifier());
  REQUIRE(std::get<std::uint64_t>(test_case.parameters().at("limit").value) == UINT64_MAX);
  auto execution = cycle.execution(test_case, "execution-request");
  REQUIRE(host.executions.created.operator_() == "Ada");
  const auto first_id = execution.identifier();
  REQUIRE(cycle.execution(test_case, "execution-request").identifier() == first_id);
  REQUIRE(cycle.execution(test_case, "another-request").identifier() != first_id);
  execution = cycle.execution(test_case, "execution-request");
  REQUIRE(execution.cycle().identifier() == cycle.identifier());
  REQUIRE(execution.test_case().identifier() == test_case.identifier());
  auto progress = execution.run();
  REQUIRE(host.executions.starts == 0);
  REQUIRE_FALSE(progress.next()->sealed);
  REQUIRE(host.executions.starts == 1);
  REQUIRE(host.executions.started_by == "Ada");
  REQUIRE(progress.next()->sealed);
  REQUIRE_FALSE(progress.next());
  REQUIRE(execution.seal().status == dokime::ResultStatus::Passed);
  REQUIRE(execution.seal().status == dokime::ResultStatus::Passed);
  auto reopened = client.executions().get(execution.identifier());
  REQUIRE(reopened.cycle().identifier() == cycle.identifier());
  REQUIRE(reopened.test_case().template_id() == "example.capture.confirmation");
  auto watch = execution.watch();
  REQUIRE_FALSE(watch.next()->sealed);
  watch.close();
  REQUIRE(host.executions.starts == 1);
  REQUIRE(host.executions.stops == 0);
  execution.stop();
  REQUIRE(host.executions.stops == 1);
  cycle.seal();
  REQUIRE(cycle.sealed());
  client.close();
  client.close();
  REQUIRE_THROWS_AS(execution.refresh(), OperationError);
}
TEST_CASE("Bound Lists Retain Cuts and Refuse Repeated Tokens") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  const auto cycles = client.cycles().list("", 1);
  REQUIRE(cycles.size() == 2);
  REQUIRE(cycles[0].identifier() == "first");
  REQUIRE(cycles[1].identifier() == "second");
  host.cycles.drift = true;
  REQUIRE_THROWS_AS(client.cycles().list("", 1), std::runtime_error);
  host.cycles.drift = false;
  host.cycles.repeat = true;
  REQUIRE_THROWS_AS(client.cycles().list("", 1), std::runtime_error);
}
TEST_CASE("Bound Calls Preserve Structured Host Failures") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  try {
    client.cases().get("missing");
    FAIL("Read Missing Case Must Fail");
  } catch (const OperationError &error) {
    REQUIRE(error.value.classification() == harmos::CLASSIFICATION_REFUSED);
    REQUIRE(error.value.code() == "case_absent");
    REQUIRE(error.value.operation() == "cases.get");
    REQUIRE(error.value.has_cause());
    REQUIRE(error.value.cause().code() == "selection_absent");
    REQUIRE(error.value.details().at("case") == "missing");
    REQUIRE(error.value.diagnostics() == "test-diagnostics");
    REQUIRE(error.value.action() == "Materialize a Case Before Reading It");
    REQUIRE(error.value.retry().retryable());
    REQUIRE(error.value.retry().attempts() == 2);
    REQUIRE(error.value.retry().max_attempts() == 3);
  }
}
TEST_CASE("Bound Readers Decode Frozen Types and Retain Evidence Cuts") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  auto cycle = client.cycle("Capture");
  const auto test_case = client.cases().get("case");
  auto execution = cycle.execution(test_case);
  host.records.execution = execution.identifier();
  host.samples.execution = execution.identifier();
  auto records = execution.records<Confirmation>();
  REQUIRE(records.count() == 2);
  REQUIRE(records.last().value);
  REQUIRE(records.read().size() == 2);
  REQUIRE(records.read(1).size() == 1);
  auto record_pages = records.pages(1);
  REQUIRE(record_pages.next()->size() == 1);
  REQUIRE(record_pages.next()->size() == 1);
  REQUIRE_FALSE(record_pages.next());
  REQUIRE(host.schemas.reads == 1);
  auto samples = execution.samples<Ready>();
  const auto rows = samples.read();
  REQUIRE(rows.size() == 2);
  REQUIRE(rows.front().value.value);
  REQUIRE(rows.front().stream == "example.samples");
  REQUIRE(host.schemas.reads == 1);
  REQUIRE(samples.read(1).size() == 1);
  REQUIRE(samples.count() == 2);
  REQUIRE(samples.last().value);
  REQUIRE(execution.records<Confirmation>("example.confirmation").count() == 2);
  REQUIRE(execution.records<Confirmation>({}, "channel_2").count() == 2);
  REQUIRE(host.records.step == "example.capture.confirmation.channel_2");
  REQUIRE_THROWS_WITH(execution.records<Confirmation>({}, "channel_3"), "Select Step channel_3: Name a Step This Case Runs: channel_2");
  auto wrong_type = execution.records<Confirmation>("example.samples");
  REQUIRE_THROWS_AS(wrong_type.last(), std::invalid_argument);
  host.records.outside = true;
  REQUIRE_THROWS_AS(records.last(), std::runtime_error);
}
TEST_CASE("The Client Answers Each Pending Prompt Once") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  auto answered = host.answers.answered.get_future();
  client.on_prompt([](const dokime::PromptQuestion &question) {
    if (question.identifier != "question" || question.execution != "execution" || question.choices != std::vector<string>{"Yes"})
      throw std::invalid_argument("Answer Test Prompt: Retain the Host Question and Choices");
    return dokime::PromptAnswer{.choice = "Yes"};
  });
  answered.get();
  client.close();
  REQUIRE(host.answers.count == 1);
}
TEST_CASE("One Call Runs a Template With Prepared Answers") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  client.plugins().register_plugin(dokime::Plugin("example", "1.0.0", {.suites = {CaptureSuite::definition()}}), "127.0.0.1:0");
  host.progress.until = host.answers.answered.get_future().share();
  host.progress.limited = host.prompts.limited = true;
  auto run = client.run<CaptureTestTemplate>({.named = {{"Continue?", {.choice = "Yes"}}}});
  REQUIRE(run.outcome().status == dokime::ResultStatus::Passed);
  REQUIRE(host.answers.count == 1);
  REQUIRE(host.executions.stops == 0);
  host.progress.until = host.executions.stopped.get_future().share();
  REQUIRE_THROWS_WITH(client.run<CaptureTestTemplate>(), "Answer Prompt Continue?: The Run Asked This Without a Prepared Answer; "
                                                         "Add It to answers Under That Name");
  REQUIRE(host.executions.stops == 1);
}
TEST_CASE("Bound Executions Refuse Foreign Cases and Incomplete Observation") {
  Host host;
  dokime::ConnectionSettings settings;
  settings.remote = host.endpoint;
  auto client = dokime::connect(settings);
  auto other = dokime::connect(settings);
  auto cycle = client.cycle("Capture");
  const auto foreign = other.cases().get("case");
  REQUIRE_THROWS_AS(cycle.execution(foreign), std::invalid_argument);
  const auto test_case = client.cases().get("case");
  host.executions.wrong_case = true;
  REQUIRE_THROWS_AS(cycle.execution(test_case), std::runtime_error);
  host.executions.wrong_case = false;
  auto execution = cycle.execution(test_case);
  host.progress.terminal = false;
  auto watch = execution.watch();
  REQUIRE(watch.next());
  REQUIRE_THROWS_AS(watch.next(), std::runtime_error);
  REQUIRE(host.executions.starts == 0);
  host.executions.refuse_start = true;
  auto run = execution.run();
  REQUIRE_THROWS_AS(run.next(), OperationError);
  host.executions.refuse_start = false;
  REQUIRE_FALSE(run.next());
}
