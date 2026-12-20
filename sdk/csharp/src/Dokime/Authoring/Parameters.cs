/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using Dokime;

namespace Dokime.Templates;

/// <summary>A file supplied by the operator or shipped under the plugin's assets/ folder.</summary>
public sealed record FileParameter(string Identifier, string Label)
{
  public string? Default
  {
    get; init;
  }
  public IReadOnlyList<string> MediaTypes { get; init; } = [];
  public bool Required { get; init; } = true;

  public static implicit operator Parameter(FileParameter value)
  {
    var result = ParameterValues.Create(value.Identifier, value.Label, Dokime.ValueType.File, "", null, null,
      value.Default is { } path ? new Value { File = new FileValue { Name = path } } : null);
    result.MediaTypes.Add(value.MediaTypes);
    result.Required = value.Required;
    return result;
  }
}

/// <summary>A number parameter; list it in a template's parameters to declare it.</summary>
public sealed record Number(string Identifier, string Label)
{
  public string Unit { get; init; } = "";
  public double? Default
  {
    get; init;
  }
  public double? Minimum
  {
    get; init;
  }
  public double? Maximum
  {
    get; init;
  }

  public static implicit operator Parameter(Number value) =>
    ParameterValues.Create(value.Identifier, value.Label, Dokime.ValueType.Number, value.Unit, value.Minimum, value.Maximum,
      value.Default is { } literal ? new Value { Number = literal } : null);
}

/// <summary>An unsigned integer parameter.</summary>
public sealed record Count(string Identifier, string Label)
{
  public string Unit { get; init; } = "";
  public ulong? Default
  {
    get; init;
  }
  public double? Minimum
  {
    get; init;
  }
  public double? Maximum
  {
    get; init;
  }

  public static implicit operator Parameter(Count value) =>
    ParameterValues.Create(value.Identifier, value.Label, Dokime.ValueType.UnsignedInteger, value.Unit, value.Minimum, value.Maximum,
      value.Default is { } literal ? new Value { UnsignedInteger = literal } : null);
}

/// <summary>A boolean parameter.</summary>
public sealed record Flag(string Identifier, string Label)
{
  public bool? Default
  {
    get; init;
  }

  public static implicit operator Parameter(Flag value) =>
    ParameterValues.Create(value.Identifier, value.Label, Dokime.ValueType.Boolean, "", null, null,
      value.Default is { } literal ? new Value { Boolean = literal } : null);
}

/// <summary>A number parameter that expands into one case per value.</summary>
public sealed record Sweep(string Identifier, string Label, IReadOnlyList<double> Values)
{
  public string Unit { get; init; } = "";

  public static implicit operator Parameter(Sweep value)
  {
    var result = ParameterValues.Create(value.Identifier, value.Label, Dokime.ValueType.Number, value.Unit, null, null, null);
    result.Expression = new ParameterExpression { Array = new ParameterExpressions() };
    foreach (var item in value.Values)
      result.Expression.Array.Values.Add(new ParameterExpression { Literal = new Value { Number = item } });
    result.Expansion = new ParameterExpansion { Cartesian = true };
    return result;
  }
}

/// <summary>A list of numbers given to one case.</summary>
public sealed record Numbers(string Identifier, string Label, IReadOnlyList<double> Values)
{
  public string Unit { get; init; } = "";
  public uint? MinimumItems
  {
    get; init;
  }
  public uint? MaximumItems
  {
    get; init;
  }

  public static implicit operator Parameter(Numbers value)
  {
    var list = new ValueList();
    foreach (var item in value.Values)
      list.Values.Add(new Value { Number = item });
    var result = ParameterValues.Create(value.Identifier, value.Label, Dokime.ValueType.List, value.Unit, null, null, new Value { List = list });
    result.ElementType = Dokime.ValueType.Number;
    if (value.MinimumItems is { } minimum)
      result.MinItems = minimum;
    if (value.MaximumItems is { } maximum)
      result.MaxItems = maximum;
    return result;
  }
}

internal static class ParameterValues
{
  internal static Parameter Create(string identifier, string label, Dokime.ValueType type, string unit, double? minimum, double? maximum, Value? literal)
  {
    var result = new Parameter
    {
      Metadata = new Metadata { Identifier = identifier, Label = label },
      Type = type,
      Unit = unit
    };
    if (minimum is { } min)
      result.Min = min;
    if (maximum is { } max)
      result.Max = max;
    if (literal is not null)
      result.Expression = new ParameterExpression { Literal = literal };
    return result;
  }
}
