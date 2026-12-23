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
#include <cstdlib>
#include <iostream>
#include <string>

// Third Party Imports
#include <catch2/catch_session.hpp>
#include <catch2/catch_test_macros.hpp>
#include <grpc/event_engine/event_engine.h>

// Local Imports
#include "../../examples/starter/src/plugin.hpp"
#include "../../examples/starter/src/plugin/suites/capture/confirmation.hpp"
#include "dokime/testing.hpp"

using dokime::Answers;
using dokime::testing::TestHost;
using starter_project::Confirmation;
using starter_project::ConfirmationTestTemplate;
using starter_project::ExamplePlugin;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

/* === Private Functions === */

/* === Entry Point === */

TEST_CASE("One Call Runs a Template on a Throwaway Host") {
  TestHost host;
  auto &client = host.client();
  client.plugins().register_plugin(ExamplePlugin{});
  auto run = client.run<ConfirmationTestTemplate>({}, Answers{.named = {{"Continue?", {.choice = "Yes"}}}});
  REQUIRE(run.records<Confirmation>().last().confirmed);
  host.close();
  REQUIRE_THROWS(host.client());
}

int main(int argc, char **argv) {
  if (argc == 2 && std::string(argv[1]) == "abandon") {
    // End as a Killed Test Does, Without Closing Anything.
    try {
      TestHost host;
      const auto cycle = host.client().cycle("Abandoned");
      std::cout << cycle.identifier() << std::endl;
      std::_Exit(3);
    } catch (const std::exception &error) {
      std::cerr << error.what() << std::endl;
      return 1;
    }
  }
  const auto result = Catch::Session{}.run(argc, argv);
  grpc_event_engine::experimental::ShutdownDefaultEventEngine();
  return result;
}
