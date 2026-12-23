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

// Third Party Imports

// Local Imports
#include "dokime/client.hpp"
#include "dokime/templates.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

struct Confirmation : dokime::templates::Record<Confirmation> {
  bool value = false;
  static dokime::templates::Row definition() {
    return {.fields = {dokime::templates::Field::of<&Confirmation::value>("Value")}};
  }
};
struct Rail : dokime::templates::Stream<Rail> {
  double voltage = 0;
  static dokime::templates::Row definition() {
    return {.label = "Rail", .fields = {dokime::templates::Field::of<&Rail::voltage>("Voltage", {.unit = "V"})}};
  }
};

// Compiler Story: Calls Are Type-Checked Without Starting a Host.
void generated_surface(dokime::detail::Transport &client) {
  const auto plugins = client.plugins.list();
  (void)plugins;
}
void bound_surface(dokime::Client &client, dokime::Execution &execution) {
  const dokime::operations::OperationValue<std::string, std::string> operation{.identifier = "example.echo"};
  auto echo = client.operation(operation);
  const auto response = echo("request");
  const auto records = execution.records<Confirmation>().read();
  const auto samples = execution.samples<Rail>("example.rail").collect();
  (void)response;
  (void)records;
  (void)samples;
}

/* === Private Functions === */

/* === Entry Point === */
