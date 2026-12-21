/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

using Dokime.Templates;

namespace Example.Plugin.Suites.Capture;

/* === Classes === */

public sealed class ConfirmationTestTemplate : TestTemplate
{
  private static readonly Dokime.Documents.Section Confirmation = new("Confirmation") { Cards = [new Dokime.Documents.Records()] };
  private static readonly Dokime.Document Report = new Dokime.Documents.Document("Confirmation Report") { Sections = [Confirmation] };
  public override Dokime.Document ExecutionDocument => Report;
  public override Dokime.Document CycleDocument => Report;

  [Step("Confirm")]
  public async Task Confirm(Context context)
  {
    var answer = await context.PromptAsync("Continue?", choices: ["Yes", "No"]);
    await context.RecordAsync(ExamplePlugin.Confirmation, answer == "Yes");
  }

  [Criterion("Confirmed")]
  public Task<bool> Confirmed(Context context)
  {
    return context.Records(ExamplePlugin.Confirmation, step: Confirm).LastAsync();
  }
}
