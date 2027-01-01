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
#include <chrono>
#include <cmath>
#include <concepts>
#include <cstdint>
#include <functional>
#include <limits>
#include <optional>
#include <set>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/expressions.hpp"
#include "dokime/rows.hpp"
#include "dokime/values.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::templates {
namespace detail {
using Instant = std::chrono::sys_time<std::chrono::nanoseconds>;
using Values = google::protobuf::Map<std::string, Value>;

template <class V> constexpr ValueType value_type() {
  if constexpr (std::is_same_v<V, bool>)
    return VALUE_TYPE_BOOLEAN;
  else if constexpr (std::is_same_v<V, double>)
    return VALUE_TYPE_NUMBER;
  else if constexpr (std::is_same_v<V, std::string>)
    return VALUE_TYPE_TEXT;
  else if constexpr (std::is_same_v<V, Instant>)
    return VALUE_TYPE_DATETIME;
  else if constexpr (std::is_same_v<V, File>)
    return VALUE_TYPE_FILE;
  else {
    static_assert(
        std::is_integral_v<V> && (sizeof(V) == 4 || sizeof(V) == 8),
        "Declare Parameter: Give It the Type bool, a 32 or 64 Bit Integer, double, std::string, a sys_time in Nanoseconds or File, "
        "One of These Made std::optional, or a std::vector of One");
    return std::is_signed_v<V> ? VALUE_TYPE_INTEGER : VALUE_TYPE_UNSIGNED_INTEGER;
  }
}
template <class V> Scalar scalar(const V &value) {
  if constexpr (value_type<V>() == VALUE_TYPE_INTEGER)
    return {static_cast<std::int64_t>(value)};
  else if constexpr (value_type<V>() == VALUE_TYPE_UNSIGNED_INTEGER)
    return {static_cast<std::uint64_t>(value)};
  else
    return {value};
}
} // namespace detail

/// What `Parameter::of` states besides the label; `V` is the member's type, or the element type of a list.
template <class V> struct ParameterOptions {
  std::optional<std::string> identifier{};
  std::string description{};
  std::string unit{};
  /// Several values, one case each when no case states one, as in `.sweep = {12.0, 24.0}`.
  std::vector<V> sweep{};
  /// The only values a case may state.
  std::vector<V> choices{};
  std::optional<double> min{};
  std::optional<double> max{};
  /// The fewest and most items a list may hold.
  std::optional<std::uint32_t> min_items{};
  std::optional<std::uint32_t> max_items{};
  /// The media types a file may have; empty accepts any.
  std::vector<std::string> media_types{};
  /// Leaves the template without a default, so every case must state one; in a `Prompt`, a `std::optional` field that opens blank
  /// and must be answered.
  bool required = false;
};

/// Declares one member of a parameters struct; the member's initializer is the default, and a `std::optional` one may stay empty.
///
///     struct SweepParameters {
///       double nominal = 12.0;
///       static std::vector<Parameter> definition() {
///         return {Parameter::of<&SweepParameters::nominal>("Nominal", {.unit = "V", .sweep = {12.0, 24.0}})};
///       }
///     };
class Parameter {
public:
  template <auto Member>
  static Parameter of(std::string label,
                      ParameterOptions<typename detail::MemberKind<decltype(detail::member_value(Member))>::Element> options = {}) {
    using P = decltype(detail::member_class(Member));
    using Kind = detail::MemberKind<decltype(detail::member_value(Member))>;
    using V = typename Kind::Element;
    Parameter result;
    auto &wire = result.declaration_;
    *wire.mutable_metadata() = metadata(build_identifier(detail::method_name<Member>(), std::move(options.identifier)), std::move(label));
    wire.mutable_metadata()->set_description(std::move(options.description));
    if (wire.metadata().label().find_first_not_of(" \t\r\n") == std::string::npos)
      throw std::invalid_argument("Declare Parameter " + wire.metadata().identifier() + ": Give It a Label");
    wire.set_type(Kind::list ? VALUE_TYPE_LIST : detail::value_type<V>());
    if (Kind::list)
      wire.set_element_type(detail::value_type<V>());
    wire.set_unit(std::move(options.unit));
    wire.set_required(!Kind::optional);
    if (options.min)
      wire.set_min(result.finite(*options.min));
    if (options.max)
      wire.set_max(result.finite(*options.max));
    if (options.min_items)
      wire.set_min_items(*options.min_items);
    if (options.max_items)
      wire.set_max_items(*options.max_items);
    wire.mutable_media_types()->Assign(options.media_types.begin(), options.media_types.end());
    if constexpr (Kind::list) {
      if (!options.sweep.empty() || !options.choices.empty())
        throw result.refuse("State sweep and choices on a Parameter That Is Not a List");
    }
    for (const auto &item : options.choices)
      *wire.add_choices() = result.encode<V>(item);
    for (const auto &item : options.sweep)
      *wire.mutable_expression()->mutable_array()->add_values()->mutable_literal() = result.encode<V>(item);
    if (!options.sweep.empty())
      wire.mutable_expansion()->set_cartesian(true);
    result.default_ = [swept = !options.sweep.empty(), required = options.required](const Parameter &self, const void *defaults,
                                                                                    dokime::detail::payloads::Parameter &target) {
      const auto &value = static_cast<const P *>(defaults)->*Member;
      if (swept) {
        // A Case Built From the Struct States Every Member, So One Left Alone Must Mean a Swept Value.
        if (self.write<Kind>(value).SerializeAsString() != target.expression().array().values(0).literal().SerializeAsString())
          throw self.refuse("Start Its Member at the First Value of sweep");
      } else if (!required) {
        if constexpr (std::is_same_v<V, File> && !Kind::list && !Kind::optional)
          if (value.name().empty())
            throw self.refuse("Start Its Member With File::shipped, or Make It required or std::optional");
        if (const auto stated = self.write<Kind>(value); !stated.has_null())
          *target.mutable_expression()->mutable_literal() = stated;
      }
    };
    result.required_ = options.required;
    result.member_ = Member;
    result.write_ = [](const Parameter &self, const void *parameters) -> std::optional<Value> {
      const auto &value = static_cast<const P *>(parameters)->*Member;
      if constexpr (std::is_same_v<V, File> && !Kind::list) {
        const File *file = nullptr;
        if constexpr (Kind::optional)
          file = value ? &*value : nullptr;
        else
          file = &value;
        // A File Still Under the Plugin's Assets Is Left to the Declared Default.
        if (file && file->asset_)
          return {};
        if (file && file->name().empty())
          throw std::invalid_argument("Create Cases: Supply the File " + self.label());
      }
      return self.write<Kind>(value);
    };
    result.read_ = [](const Parameter &self, void *parameters, const Value *value, bool execution) {
      auto &target = static_cast<P *>(parameters)->*Member;
      if (!value || value->has_null() || value->kind_case() == Value::KIND_NOT_SET) {
        if constexpr (Kind::optional)
          target.reset();
        else
          throw self.mistyped();
      } else if constexpr (Kind::list) {
        if (!value->has_list())
          throw self.mistyped();
        target.clear();
        for (const auto &item : value->list().values())
          target.push_back(self.decode<V>(item, execution));
      } else
        target = self.decode<V>(*value, execution);
    };
    return result;
  }

  const std::string &identifier() const {
    return declaration_.metadata().identifier();
  }
  const std::string &label() const {
    return declaration_.metadata().label();
  }

private:
  template <class P> friend struct ParametersCodec;
  template <class V, class P> friend documents::Expression parameter(V P::*member);
  Parameter() = default;

  std::invalid_argument refuse(const std::string &action) const {
    return std::invalid_argument("Declare Parameter " + label() + ": " + action);
  }
  std::invalid_argument mistyped() const {
    return std::invalid_argument("Read Parameter " + identifier() + ": Supply a Value of Its Declared Type");
  }
  double finite(double value) const {
    return std::isfinite(value) ? value : throw refuse("Supply Finite Numbers");
  }
  template <class V> Value encode(const V &value) const {
    if constexpr (std::is_same_v<V, double>)
      finite(value);
    return dokime::detail::encode_scalar(detail::scalar<V>(value));
  }
  template <class Kind, class M> Value write(const M &value) const {
    using V = typename Kind::Element;
    if constexpr (Kind::list) {
      Value result;
      auto *list = result.mutable_list();
      for (const V item : value)
        *list->add_values() = encode<V>(item);
      return result;
    } else if constexpr (Kind::optional) {
      if (value)
        return encode<V>(*value);
      Value result;
      result.mutable_null();
      return result;
    } else
      return encode<V>(value);
  }
  template <class V> V decode(const Value &value, bool execution) const {
    if constexpr (std::is_same_v<V, File>) {
      if (!value.has_file())
        throw mistyped();
      File file(value.file());
      file.execution_ = execution;
      return file;
    } else {
      const auto scalar = dokime::detail::decode_scalar(value);
      if constexpr (std::is_integral_v<V> && !std::is_same_v<V, bool>) {
        using Wide = std::conditional_t<std::is_signed_v<V>, std::int64_t, std::uint64_t>;
        const auto *held = std::get_if<Wide>(&scalar.value);
        if (!held || *held < static_cast<Wide>(std::numeric_limits<V>::min()) || *held > static_cast<Wide>(std::numeric_limits<V>::max()))
          throw mistyped();
        return static_cast<V>(*held);
      } else {
        const auto *held = std::get_if<V>(&scalar.value);
        if (!held)
          throw mistyped();
        return *held;
      }
    }
  }

  dokime::detail::payloads::Parameter declaration_;
  std::function<void(const Parameter &, const void *, dokime::detail::payloads::Parameter &)> default_;
  std::optional<Value> (*write_)(const Parameter &, const void *) = nullptr;
  void (*read_)(const Parameter &, void *, const Value *, bool) = nullptr;
  bool required_ = false;
  std::any member_;
};

/// A form for the operator, its fields declared like parameters; `ctx.prompt(Inspection{.note = previous})` opens it with the
/// values given and returns the values submitted.
///
///     struct Inspection {
///       std::string note;
///       std::optional<double> supply;
///       static Prompt definition() {
///         return {.label = "Charger Inspection",
///                 .fields = {Parameter::of<&Inspection::note>("Note"),
///                            Parameter::of<&Inspection::supply>("Supply Voltage", {.unit = "V", .required = true})}};
///       }
///     };
struct Prompt {
  std::string label;
  std::string description{};
  std::vector<Parameter> fields{};
  std::optional<std::string> identifier{};
};
namespace detail {
template <class T>
concept Form = requires {
  { T::definition() } -> std::same_as<Prompt>;
};
} // namespace detail

/// What a template without parameters takes.
struct NoParameters {
  static std::vector<Parameter> definition() {
    return {};
  }
};

// Reads and Writes One Parameters Struct Through Its Declaration.
template <class P> struct ParametersCodec {
  static const std::vector<Parameter> &members() {
    static const auto value = [] {
      std::vector<Parameter> members;
      if constexpr (detail::Form<P>)
        members = P::definition().fields;
      else
        members = P::definition();
      detail::list_every_member(detail::type_name<P>(), detail::count_members<P>(), members.size());
      return members;
    }();
    return value;
  }
  static std::vector<dokime::detail::payloads::Parameter> declare() {
    const P defaults{};
    std::set<std::string> names;
    std::vector<dokime::detail::payloads::Parameter> result;
    for (const auto &member : members()) {
      if (!names.insert(member.identifier()).second)
        throw member.refuse("State Another Identifier; " + member.identifier() + " Is Already Used");
      result.push_back(member.declaration_);
      member.default_(member, &defaults, result.back());
    }
    return result;
  }
  /// The fields of a form, each opening with the value it holds.
  static std::vector<dokime::detail::payloads::Parameter> ask(const P &form) {
    std::vector<dokime::detail::payloads::Parameter> result;
    for (const auto &member : members()) {
      auto field = member.declaration_;
      if (field.has_expression() || field.type() == VALUE_TYPE_FILE || field.type() == VALUE_TYPE_DATETIME)
        throw member.refuse("Ask for One Boolean, Number or Text, or a List of Them");
      if (member.required_ && field.required())
        throw member.refuse("Use required in a Prompt Only on a std::optional Field");
      field.set_required(field.required() || member.required_);
      if (const auto value = member.write_(member, &form); value && !value->has_null())
        *field.mutable_expression()->mutable_literal() = *value;
      result.push_back(std::move(field));
    }
    return result;
  }
  static P read(const detail::Values &values, bool execution) {
    P result{};
    for (const auto &member : members()) {
      const auto found = values.find(member.identifier());
      member.read_(member, &result, found == values.end() ? nullptr : &found->second, execution);
    }
    return result;
  }
  static std::vector<std::pair<std::string, Value>> write(const P &parameters) {
    std::vector<std::pair<std::string, Value>> result;
    for (const auto &member : members())
      if (auto value = member.write_(member, &parameters))
        result.emplace_back(member.identifier(), std::move(*value));
    return result;
  }
};

/// The value a run's case gives a parameter, for plots and tiles, as in `parameter(&SweepParameters::nominal)`.
template <class V, class P> documents::Expression parameter(V P::*member) {
  static_assert(!detail::Form<P>, "Read Parameter: Record What a Prompt Submitted and Read the Record's Field");
  for (const auto &declared : ParametersCodec<P>::members())
    if (const auto *known = std::any_cast<V P::*>(&declared.member_); known && *known == member) {
      dokime::detail::payloads::DataExpression message;
      message.set_parameter(declared.identifier());
      return documents::Expression(std::move(message), declared.label());
    }
  throw std::invalid_argument("Read a Parameter of " + detail::type_name<P>() + ": List the Member in Its definition()");
}

namespace detail {
template <class T>
concept Parameterized = requires { &T::parameters; };
template <class T> struct ParametersOf {
  using Type = NoParameters;
};
template <Parameterized T> struct ParametersOf<T> {
  using Type = decltype(T::parameters);
};
} // namespace detail
} // namespace dokime::templates

/* === Templates === */

/* === Public Declarations === */
