/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

/* === Imports === */

// Standard Library Imports
#include <any>
#include <cstdint>
#include <map>
#include <memory>
#include <optional>
#include <stdexcept>
#include <string>
#include <vector>

// Third Party Imports
#include <google/protobuf/descriptor.pb.h>

// Local Imports
#include "dokime/declarations.hpp"
#include "dokime/expressions.hpp"
#include "harmos/harmos.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::templates {
namespace detail {
using google::protobuf::FieldDescriptor;
using google::protobuf::FieldDescriptorProto;
using google::protobuf::Message;

// How a Member Is Stored: Alone, Optional, or as a List of One Element Type.
template <class V> struct MemberKind {
  using Element = V;
  static constexpr bool optional = false;
  static constexpr bool list = false;
};
template <class V> struct MemberKind<std::optional<V>> : MemberKind<V> {
  static constexpr bool optional = true;
};
template <class V> struct MemberKind<std::vector<V>> {
  using Element = V;
  static constexpr bool optional = false;
  static constexpr bool list = true;
};
using Bytes = std::vector<std::uint8_t>;
template <> struct MemberKind<Bytes> {
  using Element = Bytes;
  static constexpr bool optional = false;
  static constexpr bool list = false;
};
// A Record's Text Map Travels as Repeated Entries.
using TextMap = std::map<std::string, std::string>;
template <> struct MemberKind<TextMap> {
  using Element = TextMap::value_type;
  static constexpr bool optional = false;
  static constexpr bool list = true;
};

template <class V> constexpr FieldDescriptorProto::Type wire_type() {
  if constexpr (std::is_same_v<V, bool>)
    return FieldDescriptorProto::TYPE_BOOL;
  else if constexpr (std::is_same_v<V, double>)
    return FieldDescriptorProto::TYPE_DOUBLE;
  else if constexpr (std::is_same_v<V, float>)
    return FieldDescriptorProto::TYPE_FLOAT;
  else if constexpr (std::is_same_v<V, std::string>)
    return FieldDescriptorProto::TYPE_STRING;
  else if constexpr (std::is_same_v<V, Bytes>)
    return FieldDescriptorProto::TYPE_BYTES;
  else if constexpr (std::is_same_v<V, TextMap::value_type>)
    return FieldDescriptorProto::TYPE_MESSAGE;
  else {
    static_assert(std::is_integral_v<V> && (sizeof(V) == 4 || sizeof(V) == 8),
                  "Declare Field: Give It the Type bool, a 32 or 64 Bit Integer, float, double, std::string or std::vector<std::uint8_t>, "
                  "One of These Made std::optional, or a std::vector of One");
    if constexpr (sizeof(V) == 4)
      return std::is_signed_v<V> ? FieldDescriptorProto::TYPE_INT32 : FieldDescriptorProto::TYPE_UINT32;
    else
      return std::is_signed_v<V> ? FieldDescriptorProto::TYPE_INT64 : FieldDescriptorProto::TYPE_UINT64;
  }
}

template <class V> void put(Message &message, const FieldDescriptor *field, const V &value) {
  const auto &reflection = *message.GetReflection();
  const bool many = field->is_repeated();
  if constexpr (std::is_same_v<V, TextMap::value_type>) {
    auto &entry = *reflection.AddMessage(&message, field);
    entry.GetReflection()->SetString(&entry, field->message_type()->map_key(), value.first);
    entry.GetReflection()->SetString(&entry, field->message_type()->map_value(), value.second);
  } else if constexpr (std::is_same_v<V, bool>)
    many ? reflection.AddBool(&message, field, value) : reflection.SetBool(&message, field, value);
  else if constexpr (std::is_same_v<V, double>)
    many ? reflection.AddDouble(&message, field, value) : reflection.SetDouble(&message, field, value);
  else if constexpr (std::is_same_v<V, float>)
    many ? reflection.AddFloat(&message, field, value) : reflection.SetFloat(&message, field, value);
  else if constexpr (std::is_same_v<V, std::string>)
    many ? reflection.AddString(&message, field, value) : reflection.SetString(&message, field, value);
  else if constexpr (std::is_same_v<V, Bytes>)
    many ? reflection.AddString(&message, field, std::string(value.begin(), value.end()))
         : reflection.SetString(&message, field, std::string(value.begin(), value.end()));
  else if constexpr (std::is_signed_v<V> && sizeof(V) == 4)
    many ? reflection.AddInt32(&message, field, value) : reflection.SetInt32(&message, field, value);
  else if constexpr (std::is_signed_v<V>)
    many ? reflection.AddInt64(&message, field, value) : reflection.SetInt64(&message, field, value);
  else if constexpr (sizeof(V) == 4)
    many ? reflection.AddUInt32(&message, field, value) : reflection.SetUInt32(&message, field, value);
  else
    many ? reflection.AddUInt64(&message, field, value) : reflection.SetUInt64(&message, field, value);
}

template <class V> V take(const Message &message, const FieldDescriptor *field, int index) {
  const auto &reflection = *message.GetReflection();
  if constexpr (std::is_same_v<V, TextMap::value_type>) {
    const auto &entry = reflection.GetRepeatedMessage(message, field, index);
    return {entry.GetReflection()->GetString(entry, field->message_type()->map_key()),
            entry.GetReflection()->GetString(entry, field->message_type()->map_value())};
  } else if constexpr (std::is_same_v<V, bool>)
    return index < 0 ? reflection.GetBool(message, field) : reflection.GetRepeatedBool(message, field, index);
  else if constexpr (std::is_same_v<V, double>)
    return index < 0 ? reflection.GetDouble(message, field) : reflection.GetRepeatedDouble(message, field, index);
  else if constexpr (std::is_same_v<V, float>)
    return index < 0 ? reflection.GetFloat(message, field) : reflection.GetRepeatedFloat(message, field, index);
  else if constexpr (std::is_same_v<V, std::string>)
    return index < 0 ? reflection.GetString(message, field) : reflection.GetRepeatedString(message, field, index);
  else if constexpr (std::is_same_v<V, Bytes>) {
    const std::string bytes = index < 0 ? reflection.GetString(message, field) : reflection.GetRepeatedString(message, field, index);
    return Bytes(bytes.begin(), bytes.end());
  } else if constexpr (std::is_signed_v<V> && sizeof(V) == 4)
    return static_cast<V>(index < 0 ? reflection.GetInt32(message, field) : reflection.GetRepeatedInt32(message, field, index));
  else if constexpr (std::is_signed_v<V>)
    return static_cast<V>(index < 0 ? reflection.GetInt64(message, field) : reflection.GetRepeatedInt64(message, field, index));
  else if constexpr (sizeof(V) == 4)
    return static_cast<V>(index < 0 ? reflection.GetUInt32(message, field) : reflection.GetRepeatedUInt32(message, field, index));
  else
    return static_cast<V>(index < 0 ? reflection.GetUInt64(message, field) : reflection.GetRepeatedUInt64(message, field, index));
}

// Counts a Struct's Members by How Many Initializers It Takes After Its Bases, So That None Goes Unlisted.
// A Compiler That Cannot Follow Counts Fewer, Which Refuses Nothing.
struct AnyMember {
  template <class M> operator M() const;
};
template <class T, class... Bases, std::size_t... Members> constexpr bool takes(std::index_sequence<Members...>) {
  return requires { T{Bases{}..., (static_cast<void>(Members), AnyMember{})...}; };
}
template <class T, class... Bases> constexpr std::size_t count_members() {
  return []<std::size_t... Counts>(std::index_sequence<Counts...>) {
    return (std::size_t{0} + ... + (takes<T, Bases...>(std::make_index_sequence<Counts + 1>{}) ? 1 : 0));
  }(std::make_index_sequence<64>{});
}
// Refuses a Struct Whose definition() Leaves a Member Out: Its Value Would Never Be Stored.
void list_every_member(const std::string &name, std::size_t members, std::size_t listed);

template <class T, class V> T member_class(V T::*);
template <class T, class V> V member_value(V T::*);
class RowShape;
} // namespace detail

struct FieldOptions {
  std::string unit{};
};
/// Declares one member of a stream or record: plots, tiles, tables and reports read its label and unit.
class Field {
public:
  template <auto Member> static Field of(std::string label, FieldOptions options = {}) {
    using T = decltype(detail::member_class(Member));
    using V = decltype(detail::member_value(Member));
    using Kind = detail::MemberKind<V>;
    using Element = typename Kind::Element;
    Field field;
    field.contract_.set_identifier(build_identifier(detail::method_name<Member>()));
    field.contract_.set_label(std::move(label));
    field.contract_.set_unit(std::move(options.unit));
    field.wire_.set_type(detail::wire_type<Element>());
    field.wire_.set_label(Kind::list ? google::protobuf::FieldDescriptorProto::LABEL_REPEATED
                                     : google::protobuf::FieldDescriptorProto::LABEL_OPTIONAL);
    field.wire_.set_proto3_optional(Kind::optional);
    field.member_ = Member;
    field.write_ = [](const void *row, google::protobuf::Message &message, const google::protobuf::FieldDescriptor *descriptor) {
      const auto &value = static_cast<const T *>(row)->*Member;
      if constexpr (Kind::list) {
        for (auto &&item : value)
          detail::put<Element>(message, descriptor, item);
      } else if constexpr (Kind::optional) {
        if (value)
          detail::put<Element>(message, descriptor, *value);
      } else
        detail::put<Element>(message, descriptor, value);
    };
    field.read_ = [](void *row, const google::protobuf::Message &message, const google::protobuf::FieldDescriptor *descriptor) {
      auto &value = static_cast<T *>(row)->*Member;
      if constexpr (Kind::list) {
        value.clear();
        for (int index = 0; index < message.GetReflection()->FieldSize(message, descriptor); ++index)
          value.insert(value.end(), detail::take<Element>(message, descriptor, index));
      } else if constexpr (Kind::optional) {
        value.reset();
        if (message.GetReflection()->HasField(message, descriptor))
          value = detail::take<Element>(message, descriptor, -1);
      } else
        value = detail::take<Element>(message, descriptor, -1);
    };
    return field;
  }

private:
  friend class detail::RowShape;
  Field() = default;
  dokime::detail::payloads::FieldContract contract_;
  google::protobuf::FieldDescriptorProto wire_;
  std::any member_;
  void (*write_)(const void *, google::protobuf::Message &, const google::protobuf::FieldDescriptor *) = nullptr;
  void (*read_)(void *, const google::protobuf::Message &, const google::protobuf::FieldDescriptor *) = nullptr;
};

/// What a stream's or record's `definition()` answers; the name of its struct gives the identifier it leaves out.
struct Row {
  std::string label{};
  std::optional<std::string> identifier{};
  std::vector<Field> fields{};
  /// The protobuf package its rows are stored under.
  std::string package = "dokime.user";
};

template <class T> struct Stream;
template <class T> struct Record;

namespace detail {
// One Declared Row and the Protobuf Messages That Carry It.
class RowShape {
public:
  RowShape(std::string name, Row declaration, std::size_t members, void (*declare)(harmos::plugin::Plugin &));
  RowShape(const RowShape &) = delete;

  std::string name;
  std::string label;
  std::string identifier;
  const google::protobuf::Descriptor *row = nullptr;

  template <class V, class T> const dokime::detail::payloads::FieldContract &field(V T::*member) const {
    for (const auto &field : fields_)
      if (const auto *declared = std::any_cast<V T::*>(&field.member_); declared && *declared == member)
        return field.contract_;
    throw std::invalid_argument("Read a Field of " + name + ": List the Member in Its definition()");
  }
  void contracts(google::protobuf::RepeatedPtrField<dokime::detail::payloads::FieldContract> &target) const;
  void declare(harmos::plugin::Plugin &plugin) const;
  std::unique_ptr<google::protobuf::Message> message(const void *row) const;
  // One Message for a Whole Window: Every Field Repeats Its Value of Each Row.
  std::unique_ptr<google::protobuf::Message> columns() const;
  void append(google::protobuf::Message &columns, const void *row) const;
  void read(const std::string &payload, void *row) const;

private:
  std::vector<Field> fields_;
  void (*declare_)(harmos::plugin::Plugin &);
  const google::protobuf::Message *row_ = nullptr;
  const google::protobuf::Message *columns_ = nullptr;
};

// Built Once and Kept: Its Descriptors Outlive Every Message a Closing Transport May Still Hold.
template <class T> const RowShape &shape();
// Names a Declared Row Where the Library Asks for a Compiled Message.
template <class T> struct RowMessage {
  static const google::protobuf::Descriptor *descriptor() {
    return shape<T>().row;
  }
};
template <class T> const RowShape &shape() {
  using Base = std::conditional_t<std::derived_from<T, Stream<T>>, Stream<T>, Record<T>>;
  static const RowShape &value =
      *new RowShape(type_name<T>(), T::definition(), count_members<T, Base>(), [](harmos::plugin::Plugin &plugin) {
        plugin.add([](harmos::plugin::Registrar &registrar) {
          registrar.add(harmos::plugin::Descriptor<RowMessage<T>>{});
        });
      });
  return value;
}
template <class T> std::string encode(const T &row) {
  return shape<T>().message(&row)->SerializeAsString();
}
template <class T> T read(const std::string &payload) {
  T row;
  shape<T>().read(payload, &row);
  return row;
}
} // namespace detail

namespace detail {
template <class V> struct Present {
  using Type = V;
};
template <class V> struct Present<std::optional<V>> {
  using Type = V;
};
/// A Field That May Be Missing Is Typed as the Value It Holds When Present.
template <class V> using FieldOf = documents::FieldExpression<typename Present<V>::Type>;
} // namespace detail

/// A stream a template or observer names: `Rail::stream()`, or what `Rail::named(...)` returns.
struct AnyStream {
  std::string label;
  std::string identifier;
  const detail::RowShape *shape;
};
/// A record a template or observer lists: `Trip::record()`, or what `Trip::named(...)` returns.
/// The plugin stores it once under its own name, however many of them list it.
struct AnyRecord {
  std::string label;
  std::string identifier;
  const detail::RowShape *shape;
  operator documents::RecordName() const {
    return identifier;
  }
};

template <class T> struct StreamType : AnyStream {
  /// This stream's own field, as in `channel.field(&Rail::voltage)`.
  template <class V> detail::FieldOf<V> field(V T::*member) const {
    const auto &contract = shape->field(member);
    auto value = documents::field(identifier, contract.identifier());
    value.title = contract.label();
    return detail::FieldOf<V>(std::move(value));
  }
};
template <class T> struct RecordType : AnyRecord {
  /// This record's own field, as in `point.field(&LoadPoint::voltage)`.
  template <class V> detail::FieldOf<V> field(V T::*member) const {
    const auto &contract = shape->field(member);
    dokime::detail::payloads::DataExpression message;
    message.mutable_record()->set_identifier(identifier);
    message.mutable_record()->set_field(contract.identifier());
    return detail::FieldOf<V>(documents::Expression(std::move(message), contract.label()));
  }
};

/// A stream: the struct is the declaration, and each value is one row of samples.
///
///     struct Rail : Stream<Rail> {
///       double voltage = 0;
///       static Row definition() {
///         return {.label = "Output Rail", .fields = {Field::of<&Rail::voltage>("Output Voltage", {.unit = "V"})}};
///       }
///     };
template <class T> struct Stream {
  static StreamType<T> stream() {
    const auto &shape = detail::shape<T>();
    return named(shape.label, shape.identifier);
  }
  /// Another stream with these fields, under its own label and identifier.
  static StreamType<T> named(std::string label, std::string identifier) {
    return {{std::move(label), std::move(identifier), &detail::shape<T>()}};
  }
  /// One field for plots, tiles and queries, as in `Rail::field(&Rail::voltage)`.
  template <class V> static detail::FieldOf<V> field(V T::*member) {
    return stream().field(member);
  }
};
/// A record: the struct is the declaration, and each value is one a step or observer writes.
template <class T> struct Record {
  static RecordType<T> record() {
    const auto &shape = detail::shape<T>();
    return named(shape.label, shape.identifier);
  }
  /// Another record with these fields, under its own label and identifier.
  static RecordType<T> named(std::string label, std::string identifier) {
    return {{std::move(label), std::move(identifier), &detail::shape<T>()}};
  }
  /// One field for plots, tiles and queries, as in `LoadPoint::field(&LoadPoint::voltage)`.
  template <class V> static detail::FieldOf<V> field(V T::*member) {
    return record().field(member);
  }
};
} // namespace dokime::templates

/* === Templates === */

/* === Public Declarations === */
