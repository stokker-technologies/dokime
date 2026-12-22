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
#include <set>
#include <string>
#include <vector>
// Third Party Imports
#include <catch2/catch_session.hpp>
#include <catch2/catch_test_macros.hpp>
#include <catch2/matchers/catch_matchers.hpp>
#include <catch2/matchers/catch_matchers_string.hpp>
#include <google/protobuf/descriptor_database.h>
#include <google/protobuf/dynamic_message.h>
#include <google/protobuf/wrappers.pb.h>
#include <grpc/event_engine/event_engine.h>

// Local Imports
#include "../support/plugin_host.hpp"
#include "dokime/host/v1/evidence/records.pb.h"
#include "dokime/host/v1/secrets.pb.h"
#include "dokime/plugin.hpp"

using dokime::detail::payloads::RecordContracts;
using dokime::detail::payloads::StreamContracts;
using dokime::detail::payloads::Suites;
using dokime::host::v1::SecretsGetRequest;
using dokime::host::v1::SecretsGetResponse;
using dokime::host::v1::evidence::RecordsAppendRequest;
using dokime::host::v1::evidence::RecordsAppendResponse;
using google::protobuf::DescriptorPool;
using google::protobuf::DynamicMessageFactory;
using google::protobuf::StringValue;
using harmos::OperationError;
using std::string;
using std::vector;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

/* === Private Functions === */

namespace {
string address;

template <class M> M section(const harmos::plugin::v1::InstanceGetResponse &description) {
  M result;
  for (const auto &item : description.declarations().sections())
    if (item.type() == M::descriptor()->full_name())
      REQUIRE(result.ParseFromString(item.payload()));
  return result;
}
} // namespace

/* === Entry Point === */

TEST_CASE("Declared Rows Name Their Streams, Records and Document References Under the Plugin") {
  PluginHost host(address);
  const auto description = host.describe();
  const auto streams = section<StreamContracts>(description);
  REQUIRE(streams.streams_size() == 5);
  std::set<string> rails;
  for (const auto &stream : streams.streams()) {
    if (stream.identifier() == "bench.fan")
      continue;
    rails.insert(stream.identifier());
    REQUIRE(stream.fields(0).label() == "Output Voltage");
    REQUIRE(stream.fields(0).unit() == "V");
  }
  REQUIRE(rails == std::set<string>{"bench.fast", "bench.input", "bench.output", "bench.rail"});
  const auto records = section<RecordContracts>(description);
  REQUIRE(records.records_size() == 1);
  REQUIRE(records.records(0).metadata().identifier() == "bench.trip");
  REQUIRE(records.records(0).metadata().label() == "Protection Trip");
  REQUIRE(records.records(0).message() == "dokime.user.Trip");

  // Every Reference in a Document Is Stored Under the Name the Host Knows; Another Plugin's Stream Keeps Its Own.
  const auto suites = section<Suites>(description);
  const auto &item = suites.suites(0).templates(0);
  const auto &cards = item.execution_document().sections(0);
  REQUIRE(item.cycle_document().SerializeAsString() == item.execution_document().SerializeAsString());
  REQUIRE(cards.cards(1).summary().tiles(0).value().aggregate().input().record().identifier() == "bench.trip");
  const auto &plot = cards.cards(0).plot();
  REQUIRE(plot.traces(0).y().stream().identifier() == "bench.rail");
  REQUIRE(plot.traces(1).y().arithmetic().left().stream().identifier() == "bench.fast");
  REQUIRE(plot.traces(2).y().transform().at().record_type() == "bench.trip");
  REQUIRE(plot.traces(2).y().transform().at().within_s() == 0.5);
  REQUIRE(plot.traces(3).y().stream().identifier() == "other.stream");
  REQUIRE(plot.marker_records(0) == "bench.trip");
  // The Host Fills In the Declared Label and Unit, So the Document Leaves Them Unstated.
  REQUIRE(plot.traces(0).y().label().empty());
}

TEST_CASE("Observers Sample Declared Rows, Write Their Records and Start Afresh Each Period") {
  PluginHost host(address);
  // Read Rows Back Through the Types the Plugin Lists: a Window Repeats Each Field of Its Row.
  const auto description = host.describe();
  google::protobuf::SimpleDescriptorDatabase files;
  for (auto file : description.declarations().types().file()) {
    for (auto &message : *file.mutable_message_type())
      if (file.package() == "dokime.user" && message.name() == "Rail")
        for (auto &field : *message.mutable_field())
          field.set_label(google::protobuf::FieldDescriptorProto::LABEL_REPEATED);
    REQUIRE(files.Add(file));
  }
  DescriptorPool pool(&files);
  const auto *columns = pool.FindMessageTypeByName("dokime.user.Rail");
  REQUIRE(columns);
  DynamicMessageFactory factory(&pool);
  const auto decode = [&](const harmos::plugin::v1::SampleBatch &batch) {
    std::unique_ptr<google::protobuf::Message> message(factory.GetPrototype(columns)->New());
    REQUIRE(message->ParseFromString(batch.columns()));
    vector<std::pair<double, std::uint64_t>> rows;
    const auto &reflection = *message->GetReflection();
    for (int index = 0; index < reflection.FieldSize(*message, columns->field(0)); ++index)
      rows.emplace_back(reflection.GetRepeatedDouble(*message, columns->field(0), index),
                        reflection.GetRepeatedUInt64(*message, columns->field(1), index));
    return rows;
  };
  vector<RecordsAppendRequest> written;
  host.child = [&](const harmos::plugin::v1::ChildRequest &child) {
    if (child.operation() == "harmos.plugin.v1.Time/Get") {
      harmos::host::v1::TimeGetResponse response;
      response.mutable_now()->set_seconds(123);
      return response.SerializeAsString();
    }
    REQUIRE(child.operation() == "dokime.host.v1.evidence.Records/Append");
    written.push_back(harmos::plugin::decode<RecordsAppendRequest>(child.payload()));
    return RecordsAppendResponse{}.SerializeAsString();
  };

  // One Instance Answers Every Window of a Period.
  PluginHost::Samples rail(host, "bench.rail");
  rail.demand(true);
  REQUIRE(decode(rail.window(1)) == vector<std::pair<double, std::uint64_t>>{{13.0, 1}});
  REQUIRE(written.empty());
  REQUIRE(decode(rail.window(1)) == vector<std::pair<double, std::uint64_t>>{{14.0, 2}});
  REQUIRE(written.size() == 1);
  REQUIRE(written.front().kind() == "bench.trip");
  REQUIRE(written.front().execution().empty());
  REQUIRE(harmos::plugin::decode<StringValue>(written.front().payload()).value() == "Over Current");
  rail.demand(false);
  rail.demand(true);
  REQUIRE(decode(rail.window(1)) == vector<std::pair<double, std::uint64_t>>{{13.0, 1}});
  // A Record No Observer or Template Lists Fails Its Sample, Which Leaves a Gap; Sampling Goes On.
  rail.window(1);
  REQUIRE(written.size() == 2);
  REQUIRE(rail.window(1).failure() == "Find Record Stray: List It in the Records of a Template or Observer");
  REQUIRE(written.size() == 2);
  REQUIRE(decode(rail.window(1)) == vector<std::pair<double, std::uint64_t>>{{16.0, 4}});
  // A Window Holds Exactly the Rows It Is Due.
  PluginHost::Samples fast(host, "bench.fast");
  fast.demand(true);
  REQUIRE(decode(fast.window(3)) == vector<std::pair<double, std::uint64_t>>{{0.0, UINT64_MAX}, {1.0, UINT64_MAX}, {2.0, UINT64_MAX}});
  REQUIRE_THROWS_WITH(fast.window(5), Catch::Matchers::ContainsSubstring("One per Sample; Got 4"));
}

TEST_CASE("One Read Fills Several Streams") {
  PluginHost host(address);
  PluginHost::Samples supply(host, "bench.fan");
  supply.demand(true);
  const auto ticks = supply.ticks(3);
  const auto counts = [](const harmos::plugin::v1::CollectionBatch &tick) {
    std::map<string, int> result;
    for (const auto &filled : tick.streams())
      result[filled.stream()] = filled.rows_size();
    return result;
  };
  // An Empty Optional Is Left Out, and a Failed Sample Is Missing From Every Stream.
  REQUIRE(counts(ticks.at(0)) == std::map<string, int>{{"bench.input", 1}, {"bench.fan", 2}});
  REQUIRE(ticks.at(1).failure() == "Supply Disconnected");
  REQUIRE(ticks.at(1).streams().empty());
  REQUIRE(counts(ticks.at(2)) == std::map<string, int>{{"bench.input", 1}, {"bench.output", 1}});
}
TEST_CASE("Only Listed Secrets Are Read") {
  PluginHost host(address);
  host.child = [](const harmos::plugin::v1::ChildRequest &child) {
    REQUIRE(child.operation() == "dokime.host.v1.Secrets/Get");
    REQUIRE(harmos::plugin::decode<SecretsGetRequest>(child.payload()).name() == "token");
    SecretsGetResponse response;
    response.set_secret("fixture");
    return response.SerializeAsString();
  };
  REQUIRE(host.invoke<StringValue>("bench.token", StringValue{}).value() == "fixture");
  REQUIRE_THROWS_AS(host.invoke<StringValue>("bench.unlisted", StringValue{}), OperationError);
}

int main(int argc, char **argv) {
  if (argc != 3)
    return 2;
  address = argv[1];
  const auto result = Catch::Session{}.run(1, argv);
  // Stories Run in Any Order, So the Plugin Stops Once All Have; the Runner Checks That It Exits Cleanly.
  PluginHost(address).stop();
  grpc_event_engine::experimental::ShutdownDefaultEventEngine();
  return result;
}
