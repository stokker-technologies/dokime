/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

using System.Collections.Concurrent;
using System.Reflection;
using Dokime.Documents;
using Google.Protobuf;
using Google.Protobuf.Collections;
using Google.Protobuf.Reflection;
using Harmos.Plugins;
using ProtobufType = Google.Protobuf.Reflection.FieldDescriptorProto.Types.Type;
using Wire = Google.Protobuf.WireFormat.WireType;

namespace Dokime.Templates;

/// <summary>States a stream's or record's label, or the identifier it uses instead of its class name.</summary>
[AttributeUsage(AttributeTargets.Class, Inherited = false)]
public sealed class RowAttribute(string label = "") : Attribute
{
  public string Label { get; } = label;
  public string? Identifier
  {
    get; set;
  }
  /// <summary>The protobuf package its rows are stored under.</summary>
  public string Package { get; set; } = "dokime.user";
}

/// <summary>Declares one field of a stream or record: plots, tiles, tables and reports read its label and unit.</summary>
[AttributeUsage(AttributeTargets.Property)]
public sealed class FieldAttribute(string label) : Attribute
{
  public string Label { get; } = label;
  public string Unit { get; set; } = "";
}

/// <summary>What streams and records share: a class whose <see cref="FieldAttribute"/> properties are one row.</summary>
/// <remarks>Properties hold bool, int, uint, long, ulong, float, double, string or ByteString, one of these made nullable, or an
/// IReadOnlyList of one. A record may also hold an IReadOnlyDictionary of string to string.</remarks>
public abstract class Row<T> : IMessage<T> where T : Row<T>
{
  /// <summary>One field for plots, tiles and queries, as in <c>Rail.Field(row => row.Voltage)</c>.</summary>
  public static FieldExpression<TValue> Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue>> field) => new(RowShape<T>.Current.Field(field, null));
  /// <summary>A field that may be missing, typed as the value it holds when present.</summary>
  public static FieldExpression<TValue> Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue?>> field) where TValue : struct => new(RowShape<T>.Current.Field(field, null));

  MessageDescriptor IMessage.Descriptor => RowShape<T>.Current.Descriptor;
  int IMessage.CalculateSize() => RowShape<T>.Current.Slots.Sum(slot => slot.Size((T)this));
  void IMessage.WriteTo(CodedOutputStream output)
  {
    foreach (var slot in RowShape<T>.Current.Slots)
      slot.Write((T)this, output);
  }
  void IMessage.MergeFrom(CodedInputStream input)
  {
    var slots = RowShape<T>.Current.Slots;
    for (var tag = input.ReadTag(); tag != 0; tag = input.ReadTag())
      if (WireFormat.GetTagFieldNumber(tag) is var number && number <= slots.Length)
        slots[number - 1].Read((T)this, input);
      else
        input.SkipLastField();
  }
  void IMessage<T>.MergeFrom(T other) => ((IMessage)this).MergeFrom(new CodedInputStream(other.ToByteArray()));
  T IDeepCloneable<T>.Clone() => RowShape<T>.Current.Parser.ParseFrom(this.ToByteString());
  public bool Equals(T? other) => other is not null && this.ToByteString().Equals(other.ToByteString());
  public override bool Equals(object? other) => Equals(other as T);
  public override int GetHashCode() => this.ToByteString().GetHashCode();
}

/// <summary>A stream: the class is the declaration, and each instance is one row of samples.</summary>
public abstract class Stream<T> : Row<T> where T : Stream<T>
{
  /// <summary>Another stream with these fields, under its own label and identifier.</summary>
  public static StreamType<T> Named(string label, string identifier) => new(label, identifier);
}

/// <summary>A record: the class is the declaration, and each instance is one value a step or observer writes.</summary>
public abstract class Record<T> : Row<T> where T : Record<T>
{
  /// <summary>Another record with these fields, under its own label and identifier.</summary>
  public static RecordType<T> Named(string label, string identifier) => new(label, identifier);
}

/// <summary>A stream a template or observer names: <c>typeof(Rail)</c>, or what <c>Rail.Named(...)</c> returns.</summary>
public abstract class StreamType
{
  private protected StreamType(RowShape shape, string label, string identifier)
  {
    Shape = shape;
    Label = label;
    Identifier = identifier;
  }
  internal RowShape Shape
  {
    get;
  }
  public string Label
  {
    get;
  }
  public string Identifier
  {
    get;
  }
  public static implicit operator StreamType(System.Type type) => RowShape.Of(type).Declared as StreamType
    ?? throw new ArgumentException($"Name Stream {type.Name}: Derive It From Stream<{type.Name}>");
}

public sealed class StreamType<T> : StreamType where T : Stream<T>
{
  internal StreamType(string label, string identifier) : base(RowShape<T>.Current, label, identifier)
  {
  }
  /// <summary>This stream's own field, as in <c>channel.Field(row => row.Voltage)</c>.</summary>
  public FieldExpression<TValue> Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue>> field) => new(RowShape<T>.Current.Field(field, Identifier));
  /// <summary>A field that may be missing, typed as the value it holds when present.</summary>
  public FieldExpression<TValue> Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue?>> field) where TValue : struct => new(RowShape<T>.Current.Field(field, Identifier));
}

/// <summary>A record a template or observer lists: <c>typeof(LoadPoint)</c>, or what <c>LoadPoint.Named(...)</c> returns.</summary>
/// <remarks>The plugin stores it once under its own name, however many of them list it.</remarks>
public abstract class RecordType
{
  private protected RecordType(RowShape shape, string label, string identifier)
  {
    Shape = shape;
    Label = label;
    Identifier = identifier;
  }
  internal RowShape Shape
  {
    get;
  }
  public string Label
  {
    get;
  }
  public string Identifier
  {
    get;
  }
  public static implicit operator RecordType(System.Type type) => RowShape.Of(type).Declared as RecordType
    ?? throw new ArgumentException($"Name Record {type.Name}: Derive It From Record<{type.Name}>");
}

public sealed class RecordType<T> : RecordType where T : Record<T>
{
  internal RecordType(string label, string identifier) : base(RowShape<T>.Current, label, identifier)
  {
  }
  /// <summary>This record's own field, as in <c>limit.Field(row => row.Load)</c>.</summary>
  public FieldExpression<TValue> Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue>> field) => new(RowShape<T>.Current.Field(field, Identifier));
  /// <summary>A field that may be missing, typed as the value it holds when present.</summary>
  public FieldExpression<TValue> Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue?>> field) where TValue : struct => new(RowShape<T>.Current.Field(field, Identifier));
}

/// <summary>A record a document reads: its class, a named one, or the identifier of one another plugin writes.</summary>
public sealed record RecordName(string Identifier)
{
  public static implicit operator RecordName(System.Type type) => (RecordType)type;
  public static implicit operator RecordName(RecordType record) => new(record.Identifier);
  public static implicit operator RecordName(string identifier) => new(identifier);
}

/// <summary>What a row class declares, read once from its attributes.</summary>
internal abstract class RowShape
{
  private static readonly ConcurrentDictionary<System.Type, RowShape> Shapes = new();

  internal abstract System.Type Type
  {
    get;
  }
  /// <summary>The stream or record under the names its class gives it.</summary>
  internal abstract object Declared
  {
    get;
  }
  internal MessageDescriptor Descriptor { get; private protected set; } = null!;
  internal List<FieldContract> Fields { get; } = [];

  internal static RowShape Of(System.Type type) => Shapes.GetOrAdd(type, static type =>
  {
    for (var parent = type.BaseType; parent is not null; parent = parent.BaseType)
      if (parent.IsGenericType && parent.GetGenericTypeDefinition() == typeof(Row<>) && parent.GenericTypeArguments[0] == type)
        return (RowShape)typeof(RowShape<>).MakeGenericType(type).GetProperty("Current", BindingFlags.Static | BindingFlags.NonPublic)!
          .GetMethod!.Invoke(null, BindingFlags.DoNotWrapExceptions, null, null, null)!;
    throw new ArgumentException($"Name {type.Name}: Pass a Class Derived From Stream<{type.Name}> or Record<{type.Name}>");
  });

  internal void Register(Registrar registrar) => typeof(RowShape).GetMethod(nameof(RegisterWire), BindingFlags.Static | BindingFlags.NonPublic)!
    .MakeGenericMethod(Type).Invoke(null, BindingFlags.DoNotWrapExceptions, null, [registrar], null);

  private static void RegisterWire<TRow>(Registrar registrar) where TRow : IMessage<TRow>, new() => registrar.Register(new Descriptor<TRow>());
}

internal sealed class RowShape<T> : RowShape where T : Row<T>
{
  private static readonly Lazy<RowShape<T>> Known = new(() => new());
  internal static RowShape<T> Current => Known.Value;

  private readonly Dictionary<MemberInfo, int> members = [];
  private object? declared;

  private RowShape()
  {
    var type = typeof(T);
    var attribute = type.GetCustomAttribute<RowAttribute>() ?? new RowAttribute();
    var name = $"Declare {type.Name}";
    if (type.IsAbstract || type.GetConstructor([]) is null)
      throw new ArgumentException($"{name}: Keep It a Concrete Class With a Public Parameterless Constructor");
    Label = attribute.Label.Length == 0 ? AuthorNames.Label(type.Name, "") : attribute.Label;
    Identifier = Identifiers.Build(type.Name, attribute.Identifier);
    var message = new DescriptorProto { Name = type.Name };
    var record = IsBase(typeof(Record<>));
    var accessors = new List<string?>();
    var slots = new List<Slot<T>>();
    foreach (var property in type.GetProperties(BindingFlags.Instance | BindingFlags.Public).OrderBy(property => property.MetadataToken))
    {
      var field = property.GetCustomAttribute<FieldAttribute>();
      if (field is null && property.SetMethod is null)
        continue;
      if (field is null || string.IsNullOrWhiteSpace(field.Label))
        throw new ArgumentException($"{name}: Label {property.Name} With [Field(\"...\")]");
      if (property.SetMethod is null)
        throw new ArgumentException($"{name}: Give {property.Name} an init Accessor");
      if (record && property.PropertyType == typeof(IReadOnlyDictionary<string, string>))
      {
        var map = new FieldDescriptorProto
        {
          Name = Identifiers.Build(property.Name),
          Number = slots.Count + 1,
          Type = ProtobufType.Message,
          Label = FieldDescriptorProto.Types.Label.Repeated
        };
        // The Wire Format Reads a Map as Repeated Entries of a Message Named After Its Field.
        var entry = string.Concat(map.Name.Split('_', StringSplitOptions.RemoveEmptyEntries).Select(word => char.ToUpperInvariant(word[0]) + word[1..])) + "Entry";
        map.TypeName = $".{attribute.Package}.{type.Name}.{entry}";
        message.NestedType.Add(new DescriptorProto { Name = entry, Field = { Text("key", 1), Text("value", 2) }, Options = new() { MapEntry = true } });
        message.Field.Add(map);
        accessors.Add(null);
        members.Add(property, slots.Count);
        Fields.Add(new FieldContract { Identifier = map.Name, Label = field.Label, Unit = field.Unit });
        slots.Add(new MapSlot<T>(property, map.Number));
        continue;
      }
      var kind = PropertyKind.Of(property);
      if (!Scalar.Types.TryGetValue(kind.Type, out var scalar))
        throw new ArgumentException($"{name}: Give {property.Name} the Type bool, int, uint, long, ulong, float, double, string or ByteString, "
          + "One of These Made Nullable, or an IReadOnlyList of One");
      var number = slots.Count + 1;
      var wire = new FieldDescriptorProto
      {
        Name = Identifiers.Build(property.Name),
        Number = number,
        Type = scalar.Type,
        Label = kind.List ? FieldDescriptorProto.Types.Label.Repeated : FieldDescriptorProto.Types.Label.Optional
      };
      if (kind.Nullable)
      {
        wire.Proto3Optional = true;
        wire.OneofIndex = message.OneofDecl.Count;
        message.OneofDecl.Add(new OneofDescriptorProto { Name = $"_{wire.Name}" });
      }
      message.Field.Add(wire);
      accessors.Add(kind.List || kind.Nullable ? null : property.Name);
      members.Add(property, slots.Count);
      Fields.Add(new FieldContract { Identifier = wire.Name, Label = field.Label, Unit = field.Unit });
      var packed = kind.List && scalar.Wire != Wire.LengthDelimited;
      var slot = kind switch
      {
        { List: true } => typeof(ListSlot<,>),
        { Nullable: true } when kind.Type.IsValueType => typeof(NullableSlot<,>),
        { Nullable: true } => typeof(ReferenceSlot<,>),
        _ => typeof(ValueSlot<,>),
      };
      slots.Add((Slot<T>)Activator.CreateInstance(slot.MakeGenericType(type, kind.Type), property,
        scalar.Codec(WireFormat.MakeTag(number, packed ? Wire.LengthDelimited : scalar.Wire)))!);
    }
    Slots = [.. slots];
    var file = new FileDescriptorProto
    {
      Name = $"{attribute.Package.Replace('.', '/')}/{type.Name}.proto",
      Package = attribute.Package,
      Syntax = "proto3",
      MessageType = { message }
    };
    var generated = new GeneratedClrTypeInfo(type, Parser, [.. accessors!], new string[message.OneofDecl.Count], null, null, new GeneratedClrTypeInfo[message.NestedType.Count]);
    Descriptor = FileDescriptor.FromGeneratedCode(file.ToByteArray(), [], new GeneratedClrTypeInfo(null, null, [generated])).MessageTypes[0];

    static FieldDescriptorProto Text(string name, int number) =>
      new()
      {
        Name = name,
        Number = number,
        Type = ProtobufType.String,
        Label = FieldDescriptorProto.Types.Label.Optional
      };
  }

  internal override System.Type Type => typeof(T);
  internal string Label
  {
    get;
  }
  internal string Identifier
  {
    get;
  }
  internal Slot<T>[] Slots
  {
    get;
  }
  /// <summary>These rows as the columns message a host takes, which holds every field once per row.</summary>
  internal ByteString Columns(IReadOnlyList<T> rows)
  {
    var buffer = new MemoryStream();
    using (var output = new CodedOutputStream(buffer, leaveOpen: true))
      foreach (var (index, slot) in Slots.Index())
        slot.WriteColumn(rows, index + 1, output);
    return ByteString.CopyFrom(buffer.GetBuffer().AsSpan(0, (int)buffer.Length));
  }
  internal MessageParser<T> Parser { get; } = new(Activator.CreateInstance<T>);
  internal override object Declared => declared ??= Array.Find([typeof(Stream<>), typeof(Record<>)], IsBase) switch
  {
    { } kind => kind.MakeGenericType(typeof(T)).GetMethod("Named")!.Invoke(null, [Label, Identifier])!,
    null => throw new ArgumentException($"Declare {typeof(T).Name}: Derive It From Stream<{typeof(T).Name}> or Record<{typeof(T).Name}>")
  };

  internal Expression Field<TValue>(System.Linq.Expressions.Expression<Func<T, TValue>> field, string? identifier)
  {
    if (field.Body is not System.Linq.Expressions.MemberExpression { Expression: System.Linq.Expressions.ParameterExpression } member
      || !members.TryGetValue(member.Member, out var index))
      throw new ArgumentException($"Read a Field of {typeof(T).Name}: Select One Declared Property, as in {typeof(T).Name}.Field(row => row.{members.Keys.FirstOrDefault()?.Name})");
    var reference = new FieldReference { Identifier = identifier ?? Identifier, Field = Fields[index].Identifier };
    return new(IsBase(typeof(Record<>)) ? new()
    {
      Record = reference
    } : new()
    {
      Stream = reference
    }, Fields[index].Label);
  }

  private static bool IsBase(System.Type kind)
  {
    for (var parent = typeof(T).BaseType; parent is not null; parent = parent.BaseType)
      if (parent.IsGenericType && parent.GetGenericTypeDefinition() == kind)
        return true;
    return false;
  }
}

/// <summary>What a property's type says: its scalar, and whether it is a list or may be missing.</summary>
internal sealed record PropertyKind(System.Type Type, bool List, bool Nullable)
{
  internal static PropertyKind Of(PropertyInfo property)
  {
    var type = property.PropertyType;
    if (type.IsGenericType && type.GetGenericTypeDefinition() == typeof(IReadOnlyList<>))
      return new(type.GenericTypeArguments[0], true, false);
    if (System.Nullable.GetUnderlyingType(type) is { } value)
      return new(value, false, true);
    return new(type, false, !type.IsValueType && new NullabilityInfoContext().Create(property).ReadState == NullabilityState.Nullable);
  }
}

internal sealed record Scalar(ProtobufType Type, Wire Wire, Func<uint, object> Codec)
{
  internal static readonly Dictionary<System.Type, Scalar> Types = new()
  {
    [typeof(double)] = new(ProtobufType.Double, Wire.Fixed64, FieldCodec.ForDouble),
    [typeof(float)] = new(ProtobufType.Float, Wire.Fixed32, FieldCodec.ForFloat),
    [typeof(long)] = new(ProtobufType.Int64, Wire.Varint, FieldCodec.ForInt64),
    [typeof(ulong)] = new(ProtobufType.Uint64, Wire.Varint, FieldCodec.ForUInt64),
    [typeof(int)] = new(ProtobufType.Int32, Wire.Varint, FieldCodec.ForInt32),
    [typeof(uint)] = new(ProtobufType.Uint32, Wire.Varint, FieldCodec.ForUInt32),
    [typeof(bool)] = new(ProtobufType.Bool, Wire.Varint, FieldCodec.ForBool),
    [typeof(string)] = new(ProtobufType.String, Wire.LengthDelimited, FieldCodec.ForString),
    [typeof(ByteString)] = new(ProtobufType.Bytes, Wire.LengthDelimited, FieldCodec.ForBytes),
  };
}

/// <summary>One property of a row, read and written as its protobuf field.</summary>
internal abstract class Slot<T>
{
  internal abstract int Size(T row);
  internal abstract void Write(T row, CodedOutputStream output);
  internal abstract void Read(T row, CodedInputStream input);
  /// <summary>Writes this property's values over many rows as the repeated field <paramref name="number"/>.</summary>
  internal abstract void WriteColumn(IReadOnlyList<T> rows, int number, CodedOutputStream output);
}

internal sealed class ValueSlot<T, TValue>(PropertyInfo property, FieldCodec<TValue> codec) : Slot<T>
{
  private readonly Func<T, TValue> get = property.GetMethod!.CreateDelegate<Func<T, TValue>>();
  private readonly Action<T, TValue> set = property.SetMethod!.CreateDelegate<Action<T, TValue>>();
  private TValue Value(T row) => get(row) ?? throw new ArgumentException($"Write {typeof(T).Name}: Set {property.Name}, or Declare It Nullable");
  internal override int Size(T row) => codec.CalculateSizeWithTag(Value(row));
  internal override void Write(T row, CodedOutputStream output) => codec.WriteTagAndValue(output, Value(row));
  internal override void Read(T row, CodedInputStream input) => set(row, codec.Read(input));
  internal override void WriteColumn(IReadOnlyList<T> rows, int number, CodedOutputStream output)
  {
    RepeatedField<TValue> values = [.. rows.Select(Value)];
    values.WriteTo(output, codec);
  }
}

/// <summary>A field that may hold no value or several, so a stated zero is still written.</summary>
internal abstract class OpenSlot<T, TValue>(FieldCodec<TValue> codec) : Slot<T>
{
  // In a Column, Each Row Holds a Message of Its Own, Whose First Field Is Left Out With the Value.
  private static readonly Scalar Kind = Scalar.Types[typeof(TValue)];
  private static readonly FieldCodec<TValue> Element = (FieldCodec<TValue>)Kind.Codec(WireFormat.MakeTag(1, Kind.Wire));
  private protected abstract IEnumerable<TValue> Values(T row);
  private protected RepeatedField<TValue> Entries(T row) => [.. Values(row)];
  internal override int Size(T row) => Entries(row).CalculateSize(codec);
  internal override void Write(T row, CodedOutputStream output) => Entries(row).WriteTo(output, codec);
  internal override void WriteColumn(IReadOnlyList<T> rows, int number, CodedOutputStream output)
  {
    foreach (var row in rows)
    {
      var value = Entries(row);
      output.WriteTag(number, Wire.LengthDelimited);
      output.WriteLength(value.CalculateSize(Element));
      value.WriteTo(output, Element);
    }
  }
}

internal sealed class MapSlot<T>(PropertyInfo property, int number) : Slot<T>
{
  private readonly MapField<string, string>.Codec codec = new(FieldCodec.ForString(WireFormat.MakeTag(1, Wire.LengthDelimited)),
    FieldCodec.ForString(WireFormat.MakeTag(2, Wire.LengthDelimited)), WireFormat.MakeTag(number, Wire.LengthDelimited));
  private readonly Func<T, IReadOnlyDictionary<string, string>?> get = property.GetMethod!.CreateDelegate<Func<T, IReadOnlyDictionary<string, string>?>>();
  private readonly Action<T, IReadOnlyDictionary<string, string>> set = property.SetMethod!.CreateDelegate<Action<T, IReadOnlyDictionary<string, string>>>();
  private MapField<string, string> Entries(T row)
  {
    var entries = new MapField<string, string>();
    foreach (var (key, value) in get(row) ?? new Dictionary<string, string>())
      entries.Add(key, value);
    return entries;
  }
  internal override int Size(T row) => Entries(row).CalculateSize(codec);
  internal override void Write(T row, CodedOutputStream output) => Entries(row).WriteTo(output, codec);
  internal override void Read(T row, CodedInputStream input)
  {
    var entries = Entries(row);
    entries.AddEntriesFrom(input, codec);
    set(row, new Dictionary<string, string>(entries));
  }
  internal override void WriteColumn(IReadOnlyList<T> rows, int number, CodedOutputStream output) =>
    throw new NotSupportedException($"Sample {typeof(T).Name}: Keep {property.Name} in a Record, Which Is Not Sampled");
}

internal sealed class ListSlot<T, TValue>(PropertyInfo property, FieldCodec<TValue> codec) : OpenSlot<T, TValue>(codec)
{
  private readonly FieldCodec<TValue> codec = codec;
  private readonly Func<T, IReadOnlyList<TValue>?> get = property.GetMethod!.CreateDelegate<Func<T, IReadOnlyList<TValue>?>>();
  private readonly Action<T, IReadOnlyList<TValue>> set = property.SetMethod!.CreateDelegate<Action<T, IReadOnlyList<TValue>>>();
  private protected override IEnumerable<TValue> Values(T row) => get(row) ?? [];
  internal override void Read(T row, CodedInputStream input)
  {
    var values = Entries(row);
    values.AddEntriesFrom(input, codec);
    set(row, values);
  }
}

internal sealed class NullableSlot<T, TValue>(PropertyInfo property, FieldCodec<TValue> codec) : OpenSlot<T, TValue>(codec) where TValue : struct
{
  private readonly FieldCodec<TValue> codec = codec;
  private readonly Func<T, TValue?> get = property.GetMethod!.CreateDelegate<Func<T, TValue?>>();
  private readonly Action<T, TValue?> set = property.SetMethod!.CreateDelegate<Action<T, TValue?>>();
  private protected override IEnumerable<TValue> Values(T row) => get(row) is { } value ? [value] : [];
  internal override void Read(T row, CodedInputStream input) => set(row, codec.Read(input));
}

internal sealed class ReferenceSlot<T, TValue>(PropertyInfo property, FieldCodec<TValue> codec) : OpenSlot<T, TValue>(codec) where TValue : class
{
  private readonly FieldCodec<TValue> codec = codec;
  private readonly Func<T, TValue?> get = property.GetMethod!.CreateDelegate<Func<T, TValue?>>();
  private readonly Action<T, TValue?> set = property.SetMethod!.CreateDelegate<Action<T, TValue?>>();
  private protected override IEnumerable<TValue> Values(T row) => get(row) is { } value ? [value] : [];
  internal override void Read(T row, CodedInputStream input) => set(row, codec.Read(input));
}
