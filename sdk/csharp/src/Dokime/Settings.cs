// SPDX-License-Identifier: Apache-2.0

using Google.Protobuf.WellKnownTypes;

namespace Dokime.Operations;

/// <summary>Typed Settings From One Host-Validated Activation Snapshot.</summary>
public abstract class Settings
{
  private Harmos.SettingValues? values;
  public abstract IReadOnlyList<Setting> Declarations
  {
    get;
  }

  internal void Load(Harmos.SettingValues snapshot) => values = snapshot.Clone();

  protected T Read<T>(string identifier)
  {
    if (values is null || !values.Values.TryGetValue(identifier, out var value))
      throw new ArgumentException($"Read Settings: Configure {identifier} and Activate the Plugin");
    object result = value.ValueCase switch
    {
      Harmos.SettingValue.ValueOneofCase.Flag => value.Flag,
      Harmos.SettingValue.ValueOneofCase.Integer => value.Integer,
      Harmos.SettingValue.ValueOneofCase.Number => value.Number,
      Harmos.SettingValue.ValueOneofCase.Text => value.Text,
      Harmos.SettingValue.ValueOneofCase.Duration => value.Duration.ToTimeSpan(),
      _ => throw new ArgumentException($"Read Settings: Save a Typed Value for {identifier}")
    };
    return result is T typed ? typed : throw new ArgumentException($"Read Settings: Save the Declared Type for {identifier}");
  }
}

/// <summary>A Plugin Setting Operators Edit on the Host; Each Kind Carries Its Default, Bounds and Choices, Which the Host Enforces.</summary>
public abstract record Setting(string Label, string Identifier, string Description, bool Required)
{
  internal abstract Harmos.SettingDeclaration ToWire();

  private protected Harmos.SettingDeclaration Declare<T>(T value, T? minimum, T? maximum, IReadOnlyList<T>? choices, Func<T, Harmos.SettingValue> wrap)
    where T : struct
  {
    var declaration = Declare(wrap(value), choices?.Select(wrap));
    declaration.Minimum = minimum is { } low ? wrap(low) : null;
    declaration.Maximum = maximum is { } high ? wrap(high) : null;
    return declaration;
  }

  private protected Harmos.SettingDeclaration Declare(Harmos.SettingValue value, IEnumerable<Harmos.SettingValue>? choices)
  {
    var declaration = new Harmos.SettingDeclaration { Name = Identifier, Title = Label, Description = Description, Default = value, Required = Required };
    declaration.Choices.AddRange(choices ?? []);
    return declaration;
  }
}

public sealed record FlagSetting(string Label, string Identifier, bool Default, string Description = "", bool Required = false)
  : Setting(Label, Identifier, Description, Required)
{
  internal override Harmos.SettingDeclaration ToWire() => Declare(new Harmos.SettingValue { Flag = Default }, null);
}

public sealed record IntegerSetting(string Label, string Identifier, long Default, long? Minimum = null, long? Maximum = null,
    IReadOnlyList<long>? Choices = null, string Description = "", bool Required = false) : Setting(Label, Identifier, Description, Required)
{
  internal override Harmos.SettingDeclaration ToWire() => Declare(Default, Minimum, Maximum, Choices, value => new Harmos.SettingValue { Integer = value });
}

public sealed record NumberSetting(string Label, string Identifier, double Default, double? Minimum = null, double? Maximum = null,
    IReadOnlyList<double>? Choices = null, string Description = "", bool Required = false) : Setting(Label, Identifier, Description, Required)
{
  internal override Harmos.SettingDeclaration ToWire() => Declare(Default, Minimum, Maximum, Choices, value => new Harmos.SettingValue { Number = value });
}

public sealed record TextSetting(string Label, string Identifier, string Default, IReadOnlyList<string>? Choices = null, string Description = "",
    bool Required = false) : Setting(Label, Identifier, Description, Required)
{
  internal override Harmos.SettingDeclaration ToWire() =>
    Declare(new Harmos.SettingValue { Text = Default }, Choices?.Select(value => new Harmos.SettingValue { Text = value }));
}

public sealed record DurationSetting(string Label, string Identifier, TimeSpan Default, TimeSpan? Minimum = null, TimeSpan? Maximum = null,
    IReadOnlyList<TimeSpan>? Choices = null, string Description = "", bool Required = false) : Setting(Label, Identifier, Description, Required)
{
  internal override Harmos.SettingDeclaration ToWire() =>
    Declare(Default, Minimum, Maximum, Choices, value => new Harmos.SettingValue { Duration = Duration.FromTimeSpan(value) });
}
