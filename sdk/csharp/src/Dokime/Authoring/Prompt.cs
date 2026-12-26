/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

namespace Dokime.Templates;

/// <summary>A form for the operator, its fields declared like parameters with <see cref="ParameterAttribute"/>.</summary>
/// <remarks>It opens with the values it holds. A nullable field may stay blank unless it is marked <c>Required</c>.</remarks>
public abstract class Prompt : Parameters
{
  public abstract string Label
  {
    get;
  }
  public virtual string Description => "";
  public virtual string? Identifier => null;

  internal PromptDefinition Ask(string? description)
  {
    var definition = new PromptDefinition
    {
      Metadata = new Metadata { Identifier = Identifiers.Build(GetType().Name, Identifier), Label = Label },
      Message = description ?? Description
    };
    definition.Fields.Add(Declare(this));
    return definition;
  }
}

/// <summary>The operator cancelled a prompt; the step fails unless it handles this.</summary>
public sealed class PromptCancelledException(string label) : Exception($"Prompt {label}: The Operator Cancelled It; Run the Step Again to Answer It")
{
  internal Harmos.OperationException Failure => new(new Harmos.Failure
  {
    Classification = Harmos.Classification.Permanent,
    Code = "prompt_cancelled",
    Message = $"Prompt {label}: The Operator Cancelled It",
    Action = "Run the Step Again to Answer It"
  });
}
