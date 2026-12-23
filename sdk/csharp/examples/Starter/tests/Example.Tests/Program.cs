/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

using Dokime;
using Dokime.Testing;
using Example.Plugin;
using Example.Plugin.Suites.Capture;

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

// The Operator's Answer Decides the Result
await using var host = await TestHost.StartAsync();
await host.Client.Plugins.RegisterAsync(plugin);
foreach (var (answer, expected) in new[] { ("Yes", ResultStatus.Passed), ("No", ResultStatus.Failed) })
{
  var run = await host.Client.RunAsync<ConfirmationTestTemplate>(answers: new Answers { ["Continue?"] = answer });
  var outcome = await run.OutcomeAsync();
  if (outcome.Status != expected)
  {
    throw new InvalidOperationException($"Answer {answer}: Expected {expected}, Not {outcome.Status}");
  }
}
Console.WriteLine("Capture Suite Passed");
