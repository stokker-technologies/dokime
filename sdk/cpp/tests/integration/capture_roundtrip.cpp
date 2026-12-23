/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "../support/check.hpp"
#include "../support/plugin_host.hpp"
#include "dokime/plugin.hpp"
#include "dokime/plugin/v1/criteria.pb.h"
#include "dokime/plugin/v1/executions.pb.h"
#include "dokime/plugin/v1/steps.pb.h"
#include "dokime/plugin/v1/test_cases.pb.h"
#include <catch2/catch_session.hpp>
#include <grpc/event_engine/event_engine.h>

using dokime::Origin;
using dokime::detail::payloads::RecordContracts;
using dokime::detail::payloads::Suites;
using dokime::plugin::v1::CriteriaEvaluateRequest;
using dokime::plugin::v1::CriteriaEvaluateResponse;
using dokime::plugin::v1::ExecutionsCleanupRequest;
using dokime::plugin::v1::ExecutionsCleanupResponse;
using dokime::plugin::v1::StepsExecuteRequest;
using dokime::plugin::v1::StepsExecuteResponse;
using dokime::plugin::v1::TestCasesMaterializeRequest;
using dokime::plugin::v1::TestCasesMaterializeResponse;
using google::protobuf::BoolValue;
using grpc_event_engine::experimental::ShutdownDefaultEventEngine;
using harmos::CLASSIFICATION_PERMANENT;
using harmos::OperationError;
using std::invalid_argument;
using std::string;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

/* === Private Functions === */

namespace {
string address;
string placement;
} // namespace

/* === Entry Point === */

TEST_CASE("Capture Prompts, Records and Reads Declared Rows Over the Carrier") {
  // Connect to the Shared Example.
  PluginHost host(address);
  const auto description = host.describe();
  check(description.id() == "starter_project", "Wrong Plugin Connected");
  Suites suites;
  RecordContracts contracts;
  for (const auto &section : description.declarations().sections()) {
    if (section.type() == Suites::descriptor()->full_name())
      check(suites.ParseFromString(section.payload()), "Suite Did Not Decode");
    if (section.type() == RecordContracts::descriptor()->full_name())
      check(contracts.ParseFromString(section.payload()), "Records Did Not Decode");
  }
  check(contracts.records(0).metadata().identifier() == "starter_project.confirmation", "Record Was Not Qualified");
  check(contracts.records(0).message() == "dokime.user.Confirmation" && contracts.records(0).fields(0).label() == "Confirmed",
        "Record Contract Was Lost");
  const auto &binding = suites.suites(0).templates(0);
  check(binding.metadata().identifier() == "starter_project.capture.confirmation", "Explicit Template Identifier Changed");

  // Materialize Without an Execution Scope.
  TestCasesMaterializeRequest materialize;
  materialize.set_template_(binding.metadata().identifier());
  (*materialize.mutable_parameters())["limit"].set_unsigned_integer(UINT64_MAX);
  const auto test_case = host.invoke<TestCasesMaterializeResponse>(binding.materialize(), materialize).test_case();
  check(test_case.parameters().at("limit").unsigned_integer() == UINT64_MAX, "Parameter Precision Was Lost");
  check(test_case.steps(0).metadata().identifier() == "starter_project.capture.confirmation.confirm", "Step Identifier Changed");
  check(test_case.criteria(0).metadata().identifier() == "starter_project.capture.confirmation.confirmed", "Criterion Identifier Changed");

  // Answer Host Calls Deterministically and Preserve Record Bytes.
  string answer = "0";
  string saved;
  bool has_record = false;
  bool accepted = true;
  host.child = [&](const harmos::plugin::v1::ChildRequest &child) -> string {
    const auto &operation = child.operation();
    const auto &bytes = child.payload();
    if (operation == "dokime.host.v1.Prompts/Create") {
      const auto request = harmos::plugin::decode<dokime::host::v1::PromptsCreateRequest>(bytes);
      check(request.definition().actions_size() == 2, "Prompt Lost Its Actions");
      check(request.prompt() == "starter_project.capture.confirmation.question" &&
                request.definition().metadata().identifier() == "starter_project.capture.confirmation.question",
            "Short Prompt Was Not Qualified by Its Template");
      dokime::host::v1::PromptsCreateResponse response;
      response.set_accepted(accepted);
      response.set_action(answer);
      return response.SerializeAsString();
    }
    if (operation == "harmos.plugin.v1.Time/Get") {
      harmos::host::v1::TimeGetResponse response;
      response.mutable_now()->set_seconds(123);
      return response.SerializeAsString();
    }
    if (operation == "dokime.host.v1.evidence.Records/Append") {
      const auto request = harmos::plugin::decode<dokime::host::v1::evidence::RecordsAppendRequest>(bytes);
      check(request.kind() == "starter_project.confirmation" && request.execution() == "execution", "Record Declaration Was Not Resolved");
      saved = request.payload();
      has_record = true;
      return dokime::host::v1::evidence::RecordsAppendResponse{}.SerializeAsString();
    }
    if (operation == "dokime.host.v1.evidence.Records/List") {
      const auto request = harmos::plugin::decode<dokime::host::v1::evidence::RecordsListRequest>(bytes);
      check(request.record_type() == "starter_project.confirmation" &&
                request.selection().scope().step_id() == "starter_project.capture.confirmation.confirm",
            "Query Declaration Was Not Resolved");
      dokime::host::v1::evidence::RecordsListResponse response;
      if (has_record)
        response.mutable_last()->set_payload(saved);
      return response.SerializeAsString();
    }
    throw invalid_argument("Answer Child Call: Implement " + operation);
  };

  // Freeze the Case and Run Both Operator Choices.
  Origin origin;
  *origin.mutable_plugin_run()->mutable_test_case() = test_case;
  origin.mutable_plugin_run()->set_plugin("starter_project");
  origin.mutable_plugin_run()->set_template_("starter_project.capture.confirmation");
  origin.mutable_plugin_run()->set_digest(description.declarations().digest());
  *origin.mutable_plugin_run()->mutable_started_at() = description.started_at();
  StepsExecuteRequest step;
  step.set_execution("execution");
  step.set_step("starter_project.capture.confirmation.confirm");
  *step.mutable_test_case() = test_case;
  *step.mutable_origin() = origin;
  CriteriaEvaluateRequest criterion;
  criterion.set_execution("execution");
  criterion.set_criterion("starter_project.capture.confirmation.confirmed");
  *criterion.mutable_test_case() = test_case;
  *criterion.mutable_origin() = origin;
  for (const bool yes : {true, false}) {
    answer = yes ? "0" : "1";
    host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), step, "execution");
    check(harmos::plugin::decode<BoolValue>(saved).value() == yes, "Record Did Not Keep Its Field");
    const auto verdict = host.invoke<CriteriaEvaluateResponse>(test_case.criteria(0).operation(), criterion, "execution");
    check(verdict.passed() == yes, "Criterion Did Not Read the Record");
  }

  // Refuse Empty Queries, Invalid Answers and a Widened Execution Scope.
  has_record = false;
  try {
    host.invoke<CriteriaEvaluateResponse>(test_case.criteria(0).operation(), criterion, "execution");
    FAIL("Read Empty Records: Expected an Operation Error");
  } catch (const OperationError &error) {
    CHECK(error.value.classification() == CLASSIFICATION_PERMANENT);
    CHECK(error.value.operation() == test_case.criteria(0).operation());
    CHECK(!error.value.action().empty());
  }
  accepted = false;
  REQUIRE_THROWS_AS(host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), step, "execution"), OperationError);
  accepted = true;
  answer = "unknown";
  REQUIRE_THROWS_AS(host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), step, "execution"), OperationError);
  REQUIRE_THROWS_AS(host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), step, "other"), OperationError);

  // Clean Up and Stop the Selected Placement.
  ExecutionsCleanupRequest cleanup;
  cleanup.set_execution("execution");
  *cleanup.mutable_test_case() = test_case;
  *cleanup.mutable_origin() = origin;
  host.invoke<ExecutionsCleanupResponse>(binding.cleanup(), cleanup, "execution");
  host.stop();
  if (placement == "remote")
    check(host.describe().id() == "starter_project", "Remote Stop Exited the Plugin");
}

int main(int argc, char **argv) {
  if (argc != 3)
    return 2;
  address = argv[1];
  placement = argv[2];
  const auto result = Catch::Session{}.run(1, argv);
  ShutdownDefaultEventEngine();
  return result;
}
