/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "confirmation.hpp"
#include <dokime/documents.hpp>

using dokime::templates::Context;
using dokime::templates::Criterion;
using dokime::templates::Step;
using dokime::templates::Template;

/* === Macros === */
/* === Constants === */
/* === Types === */
/* === Classes === */
/* === Templates === */
/* === Public Functions === */

namespace starter_project {
void ConfirmationTestTemplate::confirm(Context &context) {
  const auto answer = context.prompt("Continue?", {"Yes", "No"});
  context.record(confirmation, answer == "Yes");
}
bool ConfirmationTestTemplate::confirmed(Context &context) {
  return context.records<&ConfirmationTestTemplate::confirm>(confirmation).last();
}
Template ConfirmationTestTemplate::definition() {
  const dokime::documents::Section section{.label = "Confirmation", .cards = {dokime::documents::Records{}}};
  const dokime::Document report = dokime::documents::Document{.label = "Confirmation Report", .sections = {section}};
  auto confirm = Step::method<&ConfirmationTestTemplate::confirm>("Confirm");
  auto confirmed = Criterion::method<&ConfirmationTestTemplate::confirmed>("Confirmed");
  return Template::from<ConfirmationTestTemplate>(
      {}, {.execution_document = report, .cycle_document = report, .steps = {confirm}, .criteria = {confirmed}});
}
} // namespace starter_project

/* === Private Functions === */
/* === Entry Point === */
