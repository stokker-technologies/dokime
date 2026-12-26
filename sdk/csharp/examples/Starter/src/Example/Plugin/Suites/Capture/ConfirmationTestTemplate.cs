/* ***
 *
 * Starter Project
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

using Dokime.Documents;
using Dokime.Templates;

namespace Example.Plugin.Suites.Capture;

/* === Classes === */

public sealed class Confirmation : Record<Confirmation>
{
  [Field("Accepted")]
  public bool Accepted
  {
    get; init;
  }
}

public sealed class ConfirmationTestTemplate : TestTemplate
{
  private static readonly Section Evidence = new("Confirmation") { Cards = [new Records()] };
  private static readonly Document Report = new("Confirmation Report") { Sections = [Evidence] };
  public override Document ExecutionDocument => Report;
  public override Document CycleDocument => Report;
  public override IReadOnlyList<RecordType> Records => [typeof(Confirmation)];

  [Step("Confirm")]
  public async Task Confirm(Context context)
  {
    var answer = await context.PromptAsync("Continue?", choices: ["Yes", "No"]);
    await context.RecordAsync(new Confirmation { Accepted = answer == "Yes" });
  }

  [Criterion("Confirmed")]
  public async Task<bool> Confirmed(Context context)
  {
    var confirmation = await context.Records<Confirmation>(step: Confirm).LastAsync();
    return confirmation.Accepted;
  }
}
