/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

using Example.Plugin;

/* === Entry Point === */

var plugin = new ExamplePlugin();
var description = plugin.Describe();
var suite = description.Suites.Single();
var template = suite.Templates.Single();
if (suite.Identifier != "starter_project.capture" || template.Identifier != "starter_project.capture.confirmation"
  || template.Steps.Single() != "starter_project.capture.confirmation.confirm"
  || template.Criteria.Single() != "starter_project.capture.confirmation.confirmed"
  || template.Records.Single() != "starter_project.confirmation"
  || !description.Operations.Any(operation => operation.Identifier == "starter_project.echo"))
{
  throw new InvalidOperationException("Describe Plugin: Restore the Authored Capture Suite and Echo Operation");
}
Console.WriteLine("Plugin Description Passed");
