/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

/* === Imports === */

#include <dokime/templates.hpp>

/* === Macros === */
/* === Constants === */
/* === Types === */
/* === Classes === */

namespace starter_project {
struct Confirmation : dokime::templates::Record<Confirmation> {
  bool confirmed = false;
  static dokime::templates::Row definition() {
    return {.label = "Confirmation", .fields = {dokime::templates::Field::of<&Confirmation::confirmed>("Confirmed")}};
  }
};
class ConfirmationTestTemplate : public dokime::templates::TestTemplate {
public:
  void confirm(dokime::templates::Context &context);
  bool confirmed(dokime::templates::Context &context);
  static dokime::templates::Template definition();
};
} // namespace starter_project

/* === Templates === */
/* === Public Declarations === */
