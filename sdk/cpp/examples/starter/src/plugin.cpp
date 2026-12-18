/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "plugin.hpp"
#include "plugin/operations/echo.hpp"
#include "plugin/suites/capture/capture.hpp"
#include "plugin/suites/capture/confirmation.hpp"

using dokime::Plugin;
using dokime::PluginSettings;
using dokime::operations::OperationValue;
using std::string;

/* === Macros === */
/* === Constants === */
/* === Types === */
/* === Classes === */
/* === Templates === */
/* === Public Functions === */

namespace starter_project {
ExamplePlugin::ExamplePlugin()
    : Plugin(Plugin::from<ExamplePlugin>("0.1.0",
                                         {.suites = {CaptureSuite::definition()},
                                          .records = {ConfirmationTestTemplate::confirmation},
                                          .operations = {OperationValue<string, string>{.identifier = "starter_project.echo", .handler = echo}},
                                          .settings = {PluginSettings::of<ConnectionSettings>()}},
                                         // The Plugin Identifier Owns Its Operations, Streams and Records; `dokime new` Names It
                                         // After the Project.
                                         "starter_project")) {}
} // namespace starter_project

/* === Private Functions === */
/* === Entry Point === */
