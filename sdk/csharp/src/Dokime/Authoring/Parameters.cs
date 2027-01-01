/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Collections;
using System.Collections.Concurrent;
using System.Globalization;
using System.Reflection;
using System.Runtime.CompilerServices;

namespace Dokime.Templates;

/// <summary>Declares one parameter of a <see cref="Parameters"/> class.</summary>
/// <remarks>The property's initializer is the default, a <c>required</c> property has none, and a nullable one may stay empty.</remarks>
[AttributeUsage(AttributeTargets.Property)]
public sealed class ParameterAttribute(string label) : Attribute
{
  public string Label { get; } = label;
  public string? Identifier
  {
    get; set;
  }
  public string Description { get; set; } = "";
  public string Unit { get; set; } = "";
  /// <summary>Several values, one case each when a case states none, as in <c>Sweep = new[] { 12.0, 24.0 }</c>.</summary>
  public object? Sweep
  {
    get; set;
  }
  /// <summary>The only values a case may state, as in <c>Choices = new[] { "slow", "fast" }</c>.</summary>
  public object? Choices
  {
    get; set;
  }
  public object? Min
  {
    get; set;
  }
  public object? Max
  {
    get; set;
  }
  /// <summary>The fewest items a list may hold.</summary>
  public uint MinItems
  {
    get; set;
  }
  /// <summary>The most items a list may hold; zero sets no limit.</summary>
  public uint MaxItems
  {
    get; set;
  }
  /// <summary>In a <see cref="Prompt"/>, a nullable field that opens blank and must be answered.</summary>
  public bool Required
  {
    get; set;
  }
  /// <summary>The media types a file may have; empty accepts any.</summary>
  public string[] MediaTypes { get; set; } = [];
}

/// <summary>What one case of a template states: each <see cref="ParameterAttribute"/> property is one parameter.</summary>
/// <remarks>Properties hold bool, int, uint, long, ulong, double, string, DateTimeOffset or <see cref="File"/>, one of these made
/// nullable, or an IReadOnlyList of one.</remarks>
public abstract class Parameters
{
  protected Parameters()
  {
    // A Swept Parameter a Case Leaves Out Starts at Its First Value.
    foreach (var member in ParameterMember.Of(GetType()).Where(member => member.Swept.Count > 0))
      member.Property.SetValue(this, member.Swept[0]);
  }

  internal static IEnumerable<Parameter> Declare(System.Type type) => Declare((Parameters)Activator.CreateInstance(type)!);

  private protected static IEnumerable<Parameter> Declare(Parameters defaults)
  {
    var names = new HashSet<string>(StringComparer.Ordinal);
    foreach (var member in ParameterMember.Of(defaults.GetType()))
      yield return names.Add(member.Identifier) ? member.Declare(defaults)
        : throw new ArgumentException($"Declare Parameter {member.Label}: State Another Identifier; {member.Identifier} Is Already Used");
  }

  internal static Parameters Read(System.Type type, IReadOnlyDictionary<string, Value> values, bool execution)
  {
    var result = (Parameters)Activator.CreateInstance(type)!;
    foreach (var member in ParameterMember.Of(type))
      member.Read(result, values.GetValueOrDefault(member.Identifier), execution);
    return result;
  }

  /// <summary>The values this case states; a file still under the plugin's assets is left to the declared default.</summary>
  internal IEnumerable<KeyValuePair<string, Value>> Write()
  {
    foreach (var member in ParameterMember.Of(GetType()))
      if (member.Property.GetValue(this) is not File { Asset: true } and var value)
        yield return new(member.Identifier, Scalars.Encode(value));
  }
}

/// <summary>Names the parameters a class declares in documents.</summary>
public static class ParameterFields
{
  extension<T>(T) where T : Parameters
  {
    /// <summary>The value a run's case gives a parameter, as in <c>LoadParameters.Field(row => row.Nominal)</c>.</summary>
    public static Documents.Expression Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue>> parameter)
    {
      if (typeof(Prompt).IsAssignableFrom(typeof(T)))
        throw new ArgumentException($"Read {typeof(T).Name}: Record What Was Submitted and Read the Record's Field");
      var property = (parameter.Body as System.Linq.Expressions.MemberExpression)?.Member;
      var member = ParameterMember.Of(typeof(T)).FirstOrDefault(member => member.Property.Name == property?.Name)
        ?? throw new ArgumentException($"Read a Parameter of {typeof(T).Name}: Select One Declared Property");
      return new(new()
      {
        Parameter = member.Identifier
      }, member.Label);
    }
  }
}

internal sealed class ParameterMember
{
  private static readonly ConcurrentDictionary<System.Type, ParameterMember[]> Known = new();
  private static readonly Dictionary<System.Type, (ValueType Type, string Name)> Types = new()
  {
    [typeof(bool)] = (ValueType.Boolean, "a Boolean"),
    [typeof(int)] = (ValueType.Integer, "an Integer"),
    [typeof(long)] = (ValueType.Integer, "an Integer"),
    [typeof(uint)] = (ValueType.UnsignedInteger, "an Unsigned Integer"),
    [typeof(ulong)] = (ValueType.UnsignedInteger, "an Unsigned Integer"),
    [typeof(double)] = (ValueType.Number, "a Number"),
    [typeof(string)] = (ValueType.Text, "a Text"),
    [typeof(DateTimeOffset)] = (ValueType.Datetime, "a Date and Time"),
    [typeof(File)] = (ValueType.File, "a File"),
  };
  private readonly ParameterAttribute attribute;
  private readonly PropertyKind kind;

  private ParameterMember(PropertyInfo property, ParameterAttribute attribute)
  {
    this.attribute = attribute;
    Property = property;
    kind = PropertyKind.Of(property);
    Identifier = Identifiers.Build(property.Name, attribute.Identifier);
    if (string.IsNullOrWhiteSpace(Label))
      throw new ArgumentException($"Declare Parameter {property.Name}: Give It a Label");
    if (!Types.ContainsKey(kind.Type))
      throw Refuse("Give It the Type bool, int, uint, long, ulong, double, string, DateTimeOffset or File, One of These Made Nullable, "
        + "or an IReadOnlyList of One");
    if (property.SetMethod is null)
      throw Refuse("Give Its Property an init Accessor");
    Swept = Values(attribute.Sweep, "Sweep");
  }

  internal PropertyInfo Property
  {
    get;
  }
  internal string Label => attribute.Label;
  internal string Identifier
  {
    get;
  }
  internal IReadOnlyList<object> Swept
  {
    get;
  }

  internal static ParameterMember[] Of(System.Type type) => Known.GetOrAdd(type, static type =>
  [
    .. from property in type.GetProperties(BindingFlags.Instance | BindingFlags.Public)
       let attribute = property.GetCustomAttribute<ParameterAttribute>()
       where attribute is not null
       orderby Depth(property.DeclaringType!), property.MetadataToken
       select new ParameterMember(property, attribute)
  ]);

  internal Parameter Declare(object defaults)
  {
    var form = defaults is Prompt;
    var type = Types[kind.Type].Type;
    if (form && (Swept.Count > 0 || type is ValueType.File or ValueType.Datetime))
      throw Refuse("Ask for One Boolean, Number or Text, or a List of Them");
    if (attribute.Required && !(form && kind.Nullable))
      throw Refuse("Use Required Only on a Nullable Field of a Prompt");
    var result = new Parameter
    {
      Metadata = new Metadata { Identifier = Identifier, Label = Label, Description = attribute.Description },
      Type = kind.List ? ValueType.List : type,
      ElementType = kind.List ? type : ValueType.Unspecified,
      Unit = attribute.Unit,
      Required = !kind.Nullable || attribute.Required
    };
    if (Bound(attribute.Min) is { } minimum)
      result.Min = minimum;
    if (Bound(attribute.Max) is { } maximum)
      result.Max = maximum;
    if (attribute.MinItems > 0)
      result.MinItems = attribute.MinItems;
    if (attribute.MaxItems > 0)
      result.MaxItems = attribute.MaxItems;
    result.MediaTypes.Add(attribute.MediaTypes);
    result.Choices.Add(Values(attribute.Choices, "Choices").Select(Encode));
    if (Swept.Count > 0)
    {
      result.Expression = new ParameterExpression { Array = new ParameterExpressions() };
      result.Expression.Array.Values.Add(Swept.Select(value => new ParameterExpression { Literal = Encode(value) }));
      result.Expansion = new ParameterExpansion { Cartesian = true };
    }
    else if (form || Property.GetCustomAttribute<RequiredMemberAttribute>() is null)
    {
      if (Property.GetValue(defaults) is { } stated)
        result.Expression = new ParameterExpression { Literal = Encode(stated) };
      else if (!kind.Nullable)
        throw Refuse("Give Its Property an Initializer, or Make It required or Nullable");
    }
    return result;
  }

  internal void Read(object parameters, Value? value, bool execution)
  {
    if (value is null or { KindCase: Value.KindOneofCase.None or Value.KindOneofCase.Null })
    {
      if (!kind.Nullable)
        throw new ArgumentException($"Read Parameter {Identifier}: Supply {(kind.List ? "a List" : Types[kind.Type].Name)}");
      Property.SetValue(parameters, null);
      return;
    }
    if (!kind.List)
    {
      Property.SetValue(parameters, Decode(value, execution));
      return;
    }
    if (value.List is null)
      throw new ArgumentException($"Read Parameter {Identifier}: Supply a List");
    var items = Array.CreateInstance(kind.Type, value.List.Values.Count);
    for (var index = 0; index < items.Length; index++)
      items.SetValue(Decode(value.List.Values[index], execution), index);
    Property.SetValue(parameters, items);
  }

  private object Decode(Value value, bool execution) => (Types[kind.Type].Type, value.KindCase) switch
  {
    (ValueType.Boolean, Value.KindOneofCase.Boolean) => value.Boolean,
    (ValueType.Integer, Value.KindOneofCase.Integer) => Convert.ChangeType(value.Integer, kind.Type, CultureInfo.InvariantCulture),
    (ValueType.UnsignedInteger, Value.KindOneofCase.UnsignedInteger) => Convert.ChangeType(value.UnsignedInteger, kind.Type, CultureInfo.InvariantCulture),
    (ValueType.Number, Value.KindOneofCase.Number) => value.Number,
    (ValueType.Text, Value.KindOneofCase.Text) => value.Text,
    (ValueType.Datetime, Value.KindOneofCase.Datetime) => value.Datetime.ToDateTimeOffset(),
    (ValueType.File, Value.KindOneofCase.File) => File.Read(value.File, execution),
    _ => throw new ArgumentException($"Read Parameter {Identifier}: Supply {Types[kind.Type].Name}")
  };

  private Value Encode(object value) => value is double number && !double.IsFinite(number)
    || value is IEnumerable<double> numbers && !numbers.All(double.IsFinite) ? throw Refuse("Supply Finite Numbers") : Scalars.Encode(value);

  private double? Bound(object? value) => value is null ? null
    : value is not (int or uint or long or ulong or float or double) ? throw Refuse("Bound It With Numbers")
    : Convert.ToDouble(value, CultureInfo.InvariantCulture) is var bound && double.IsFinite(bound) ? bound : throw Refuse("Supply Finite Numbers");

  /// <summary>An attribute's values as this parameter's own type; a whole number may stand for a double.</summary>
  private object[] Values(object? values, string name)
  {
    if (values is null)
      return [];
    var stated = values is Array { Length: > 0 } items && !kind.List ? items.Cast<object?>().ToArray()
      : throw Refuse($"Give {name} an Array of {kind.Type.Name} Values, on a Parameter That Is Not a List");
    return [.. stated.Select(value => value?.GetType() == kind.Type ? value
      : value is int or uint or long or ulong or double && Types[kind.Type].Type is ValueType.Integer or ValueType.UnsignedInteger or ValueType.Number
        ? Convert.ChangeType(value, kind.Type, CultureInfo.InvariantCulture)!
        : throw Refuse($"Give {name} Only {kind.Type.Name} Values"))];
  }

  private ArgumentException Refuse(string action) => new($"Declare Parameter {Label}: {action}");
  private static int Depth(System.Type? type) => type is null ? 0 : 1 + Depth(type.BaseType);
}
