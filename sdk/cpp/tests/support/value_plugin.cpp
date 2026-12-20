/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "dokime/plugin.hpp"
#include <grpc/event_engine/event_engine.h>
#include <iostream>

using dokime::Metadata;
using dokime::Plugin;
using dokime::PluginOperation;
using dokime::Scalar;
using dokime::operations::Context;
using dokime::operations::OperationValue;
using dokime::operations::Visibility;
using grpc_event_engine::experimental::ShutdownDefaultEventEngine;
using std::cerr;
using std::exception;
using std::int64_t;
using std::move;
using std::string;
using std::vector;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

// A Public Echo That Forwards Through a Private Local Operation.
template <class T> vector<PluginOperation> echo(const string &name) {
  const OperationValue<T, T> local{
      .identifier = "values.local." + name, .visibility = Visibility::Private, .handler = [](Context &, T request) {
        return request;
      }};
  const OperationValue<T, T> forward{.identifier = "values." + name, .handler = [local](Context &context, T request) {
                                       return context.operation(local)(request);
                                     }};
  return {local, forward};
}

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */

int main() {
  int result = 0;
  try {
    const OperationValue<Metadata, Metadata> untyped{.identifier = "values.untyped", .handler = [](Context &context, Metadata request) {
                                                       auto payload = dokime::json("{}");
                                                       (*payload.mutable_fields())["identifier"].set_string_value(request.identifier());
                                                       const auto response = context.operation("device.measure", payload);
                                                       Metadata result;
                                                       result.set_identifier(response.fields().at("identifier").string_value());
                                                       result.set_label(response.fields().at("label").string_value());
                                                       return result;
                                                     }};
    vector<PluginOperation> operations{untyped};
    for (auto group : {echo<string>("text"), echo<bool>("flag"), echo<int64_t>("count"), echo<double>("number")})
      operations.insert(operations.end(), group.begin(), group.end());
    Plugin plugin("values", "1.0.0",
                  {.description = "Echoes values.",
                   .tags = {"bench"},
                   .attributes = {{"bus", Scalar{string("can")}}, {"channels", Scalar{vector<Scalar>{}}}},
                   .operations = move(operations)});
    plugin.serve();
  } catch (const exception &error) {
    cerr << error.what() << '\n';
    result = 1;
  }
  ShutdownDefaultEventEngine();
  return result;
}
