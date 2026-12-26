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
#include <map>
#include <string>
#include <vector>

// Third Party Imports
#include <catch2/catch_session.hpp>
#include <catch2/catch_test_macros.hpp>
#include <catch2/matchers/catch_matchers_string.hpp>
#include <google/protobuf/empty.pb.h>
#include <grpc/event_engine/event_engine.h>

// Local Imports
#include "../support/plugin_host.hpp"
#include "dokime/host/v1/evidence.pb.h"
#include "dokime/host/v1/evidence/notes.pb.h"
#include "dokime/host/v1/evidence/records.pb.h"
#include "dokime/host/v1/evidence/samples.pb.h"
#include "dokime/host/v1/files/captures.pb.h"
#include "dokime/plugin.hpp"
#include "dokime/plugin/v1/criteria.pb.h"
#include "dokime/plugin/v1/steps.pb.h"
#include "dokime/plugin/v1/test_cases.pb.h"

using Catch::Matchers::ContainsSubstring;
using dokime::TestCase;
using dokime::plugin::v1::CriteriaEvaluateRequest;
using dokime::plugin::v1::CriteriaEvaluateResponse;
using dokime::plugin::v1::StepsExecuteRequest;
using dokime::plugin::v1::StepsExecuteResponse;
using dokime::plugin::v1::TestCasesMaterializeRequest;
using dokime::plugin::v1::TestCasesMaterializeResponse;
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

TestCase materialize(PluginHost &host, const string &choice) {
  TestCasesMaterializeRequest request;
  request.set_template_("channels.sweep.channels");
  (*request.mutable_parameters())["choice"].set_text(choice);
  return host.invoke<TestCasesMaterializeResponse>("channels.sweep.channels.materialize", request).test_case();
}
template <class Request> Request run(const TestCase &test_case) {
  Request request;
  request.set_execution("run");
  *request.mutable_test_case() = test_case;
  auto *origin = request.mutable_origin()->mutable_plugin_run();
  origin->set_plugin("channels");
  origin->set_template_("channels.sweep.channels");
  *origin->mutable_test_case() = test_case;
  return request;
}
} // namespace

/* === Entry Point === */

TEST_CASE("Steps Sharing a Method Keep Their Own Arguments and Evidence") {
  // Two Steps of the Case Run the One Declared Method.
  PluginHost host(address);
  host.describe();
  auto test_case = materialize(host, "channels");
  REQUIRE(test_case.steps_size() == 2);
  REQUIRE(test_case.steps(0).metadata().identifier() == "channels.sweep.channels.channel_2");
  REQUIRE(test_case.steps(1).metadata().label() == "Channel 4");
  REQUIRE(test_case.steps(1).operation() == "channels.sweep.channels.measure");

  // Each Runs With Its Own Argument, and the Criterion Reads One of Them.
  std::map<string, string> stored;
  std::map<string, std::vector<dokime::host::v1::evidence::SamplesAppendRequest>> sampled;
  string running;
  host.child = [&](const harmos::plugin::v1::ChildRequest &child) -> string {
    if (child.operation() == "harmos.plugin.v1.Time/Get") {
      harmos::host::v1::TimeGetResponse response;
      response.mutable_now()->set_seconds(123);
      return response.SerializeAsString();
    }
    if (child.operation() == "dokime.host.v1.evidence.Records/Append") {
      stored[running] = harmos::plugin::decode<dokime::host::v1::evidence::RecordsAppendRequest>(child.payload()).payload();
      return dokime::host::v1::evidence::RecordsAppendResponse{}.SerializeAsString();
    }
    if (child.operation() == "dokime.host.v1.evidence.Samples/Append") {
      auto &parts = sampled[running];
      parts.push_back(harmos::plugin::decode<dokime::host::v1::evidence::SamplesAppendRequest>(child.payload()));
      dokime::host::v1::evidence::SamplesAppendResponse response;
      response.mutable_start_at()->set_seconds(100);
      if (parts.back().has_start_at())
        *response.mutable_start_at() = parts.back().start_at();
      return response.SerializeAsString();
    }
    if (child.operation() == "dokime.host.v1.evidence.Samples/Count") {
      dokime::host::v1::evidence::SamplesCountResponse response;
      response.set_count(2);
      return response.SerializeAsString();
    }
    if (child.operation() == "dokime.host.v1.Evidence/Statistics") {
      dokime::host::v1::EvidenceStatisticsResponse response;
      auto *statistics = response.mutable_statistics();
      if (!harmos::plugin::decode<dokime::host::v1::EvidenceStatisticsRequest>(child.payload()).step().empty())
        return response.SerializeAsString();
      statistics->set_count(2);
      for (auto *whole : {statistics->mutable_min(), statistics->mutable_max(), statistics->mutable_first(), statistics->mutable_last()})
        whole->set_unsigned_integer(UINT64_MAX);
      statistics->mutable_sum()->mutable_exact()->set_numerator("36893488147419103230");
      statistics->mutable_sum()->mutable_exact()->set_denominator("1");
      for (auto *half : {statistics->mutable_mean(), statistics->mutable_median(), statistics->mutable_p05(), statistics->mutable_p95(),
                         statistics->mutable_p99()}) {
        half->mutable_exact()->set_numerator("7");
        half->mutable_exact()->set_denominator("2");
      }
      return response.SerializeAsString();
    }
    const auto request = harmos::plugin::decode<dokime::host::v1::evidence::RecordsListRequest>(child.payload());
    dokime::host::v1::evidence::RecordsListResponse response;
    response.mutable_last()->set_payload(stored.at(request.selection().scope().step_id()));
    return response.SerializeAsString();
  };
  for (const auto &step : test_case.steps()) {
    running = step.metadata().identifier();
    auto request = run<StepsExecuteRequest>(test_case);
    request.set_step(running);
    host.invoke<StepsExecuteResponse>(step.operation(), request, "run");
  }
  REQUIRE(stored.at("channels.sweep.channels.channel_2") != stored.at("channels.sweep.channels.channel_4"));

  // Each Also Wrote Its Waveform, in Messages of at Most 1 MiB That Follow Each Other and Count Down the Rows Left.
  const auto &parts = sampled.at("channels.sweep.channels.channel_2");
  REQUIRE(parts.size() > 1);
  REQUIRE_FALSE(parts.front().has_start_at());
  std::uint64_t sent = 0;
  for (const auto &part : parts) {
    REQUIRE(part.stream() == "channels.waveform");
    REQUIRE(part.interval_ns() == 1000);
    REQUIRE(part.remaining() == 200000 - sent);
    REQUIRE(part.columns().size() <= 1024 * 1024);
    if (sent > 0)
      REQUIRE((part.start_at().seconds() == 100 && part.start_at().nanos() == static_cast<int>(sent * 1000)));
    sent += part.count();
  }
  REQUIRE(sent == 200000);
  auto evaluate = run<CriteriaEvaluateRequest>(test_case);
  evaluate.set_criterion(test_case.criteria(0).metadata().identifier());
  const auto answer = host.invoke<CriteriaEvaluateResponse>(test_case.criteria(0).operation(), evaluate, "run");
  const auto &checks = answer.checks().checks();
  REQUIRE(checks.size() == 4);
  REQUIRE((checks[0].value().unsigned_integer() == 2 && checks[0].equals().integer() == 2 && !checks[0].has_max()));
  REQUIRE((checks[1].label() == "Highest Energy" && checks[1].max().unsigned_integer() == UINT64_MAX && checks[1].unit() == "J"));
  REQUIRE((checks[2].value().number() == 3.5 && checks[2].min().number() == 3.5));
  REQUIRE((checks[3].value().text() == "4" && checks[3].equals().text() == "4"));

  // A Case the Template No Longer Builds Is Refused, as Are Steps It Cannot Run.
  test_case.mutable_steps()->RemoveLast();
  auto stale = run<StepsExecuteRequest>(test_case);
  stale.set_step(test_case.steps(0).metadata().identifier());
  REQUIRE_THROWS_WITH(host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), stale, "run"),
                      ContainsSubstring("Create the Case Again"));
  for (const auto &[choice, refusal] :
       std::map<string, string>{{"undeclared", "Materialize Step Other: Pass a Method the Template Declares"},
                                {"missing", "Materialize Step Measure: Pass the Arguments Its Method Takes"},
                                {"repeated", "Materialize Step Channel 2: Give It an identifier No Other"}})
    REQUIRE_THROWS_WITH(materialize(host, choice), ContainsSubstring(refusal));

  // A Form Opens With the Values Given, Returns the Ones Submitted, and Fails Its Step When Cancelled.
  test_case = materialize(host, "inspection");
  bool accepted = true;
  host.child = [&](const harmos::plugin::v1::ChildRequest &child) -> string {
    REQUIRE(child.operation() == "dokime.host.v1.Prompts/Create");
    const auto request = harmos::plugin::decode<dokime::host::v1::PromptsCreateRequest>(child.payload());
    const auto &form = request.definition();
    REQUIRE(request.prompt() == "channels.sweep.channels.inspection");
    REQUIRE(form.message() == "Look at the Indicator");
    REQUIRE((form.fields(0).expression().literal().text() == "Steady" && !form.fields(2).expression().literal().boolean()));
    REQUIRE((form.fields(1).required() && !form.fields(1).has_expression() && form.fields(1).unit() == "V"));
    dokime::host::v1::PromptsCreateResponse response;
    response.set_accepted(accepted);
    (*response.mutable_values())["note"].set_text("Steady");
    (*response.mutable_values())["supply"].set_number(12.5);
    (*response.mutable_values())["passed"].set_boolean(true);
    return response.SerializeAsString();
  };
  auto inspect = run<StepsExecuteRequest>(test_case);
  inspect.set_step(test_case.steps(0).metadata().identifier());
  host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), inspect, "run");
  accepted = false;
  REQUIRE_THROWS_WITH(host.invoke<StepsExecuteResponse>(test_case.steps(0).operation(), inspect, "run"),
                      ContainsSubstring("Prompt Charger Inspection: The Operator Cancelled It"));

  // A Capture Started in One Step Stops in the Next; Each Source Is Sent as Written, and a Setting Replaces the Interval of One Second.
  test_case = materialize(host, "capture");
  std::vector<string> captured;
  host.child = [&](const harmos::plugin::v1::ChildRequest &child) -> string {
    const auto call = child.operation().substr(child.operation().rfind('.') + 1);
    if (call == "Captures/Copy") {
      const auto request = harmos::plugin::decode<dokime::host::v1::files::CapturesCopyRequest>(child.payload());
      captured.push_back("copy " + request.source().plugin() + " to " + request.output());
      return dokime::host::v1::files::CapturesCopyResponse{}.SerializeAsString();
    }
    if (call == "Captures/Stream") {
      const auto request = harmos::plugin::decode<dokime::host::v1::files::CapturesStreamRequest>(child.payload());
      captured.push_back("stream " + request.source().host() + "/" + request.source().include(0) + " but " + request.source().exclude(0) +
                         " to " + request.output() + " every " + std::to_string(request.interval_ms()) + " ms");
      dokime::host::v1::files::CapturesStreamResponse response;
      response.set_capture_id(7);
      return response.SerializeAsString();
    }
    if (call == "Captures/Mirror") {
      const auto request = harmos::plugin::decode<dokime::host::v1::files::CapturesMirrorRequest>(child.payload());
      captured.push_back("mirror " + request.source().plugin() + (request.source().newest() ? "/newest " : "/") +
                         request.source().include(0) + " to " + request.output() + " every " + std::to_string(request.interval_ms()) +
                         " ms");
      dokime::host::v1::files::CapturesMirrorResponse response;
      response.set_capture_id(8);
      return response.SerializeAsString();
    }
    if (call == "Captures/Stop") {
      captured.push_back(
          "stop " + std::to_string(harmos::plugin::decode<dokime::host::v1::files::CapturesStopRequest>(child.payload()).capture_id()));
      dokime::host::v1::files::CapturesStopResponse response;
      response.add_artifacts()->set_size_bytes(40);
      response.add_gaps()->set_offset(32);
      return response.SerializeAsString();
    }
    if (call == "Notes/Create") {
      // Without an Owner, a Note Belongs to the Calling Plugin's Own Execution.
      const auto request = harmos::plugin::decode<dokime::host::v1::evidence::NotesCreateRequest>(child.payload());
      REQUIRE_FALSE(request.owner().has_owner());
      captured.push_back("note " + request.value().message());
      dokime::host::v1::evidence::NotesCreateResponse response;
      response.mutable_note()->mutable_scope()->set_execution_id("run");
      return response.SerializeAsString();
    }
    REQUIRE(call == "Settings/List");
    harmos::host::v1::plugins::SettingsListResponse response;
    (*response.mutable_value()->mutable_values())["poll_interval"].mutable_duration()->set_nanos(250000000);
    return response.SerializeAsString();
  };
  for (const auto &step : test_case.steps()) {
    auto request = run<StepsExecuteRequest>(test_case);
    request.set_step(step.metadata().identifier());
    host.invoke<StepsExecuteResponse>(step.operation(), request, "run");
  }
  REQUIRE(captured == std::vector<string>{
                          "copy /etc/device/config.toml to config.toml", "stream /var/log/device/*.log but old.log to logs every 1000 ms",
                          "mirror /var/log/device/newest *.log to latest every 250 ms", "stop 7", "note 40 B, a Gap After 32 B"});
  host.stop();
}

int main(int argc, char **argv) {
  if (argc != 3)
    return 2;
  address = argv[1];
  const auto result = Catch::Session{}.run(1, argv);
  grpc_event_engine::experimental::ShutdownDefaultEventEngine();
  return result;
}
