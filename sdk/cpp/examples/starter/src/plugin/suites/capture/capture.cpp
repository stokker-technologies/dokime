/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "capture.hpp"
#include "confirmation.hpp"

using dokime::Suite;

/* === Macros === */
/* === Constants === */
/* === Types === */
/* === Classes === */
/* === Templates === */
/* === Public Functions === */

namespace starter_project {
Suite CaptureSuite::definition() {
  return Suite::from<CaptureSuite>({}, {.identifier = "starter_project.capture", .templates = {ConfirmationTestTemplate::definition()}});
}
} // namespace starter_project

/* === Private Functions === */
/* === Entry Point === */
