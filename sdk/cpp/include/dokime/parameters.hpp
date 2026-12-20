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
#include <cstdint>
#include <optional>
#include <string>
#include <utility>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/messages.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

namespace dokime::authoring {

/* === Classes === */

// Each parameter is an aggregate with named fields that converts to the canonical message.
namespace detail {
inline dokime::Parameter parameter(const std::string &identifier, const std::string &label, ValueType kind, const std::string &unit,
                                   std::optional<double> minimum, std::optional<double> maximum) {
  dokime::Parameter result;
  result.mutable_metadata()->set_identifier(identifier);
  result.mutable_metadata()->set_label(label);
  result.set_type(kind);
  result.set_unit(unit);
  if (minimum)
    result.set_min(*minimum);
  if (maximum)
    result.set_max(*maximum);
  return result;
}
} // namespace detail

struct FileParameter {
  std::string id;
  std::string label;
  std::optional<std::string> default_value{};
  std::vector<std::string> media_types{};
  bool required = false;
  operator dokime::Parameter() const {
    auto result = detail::parameter(id, label, VALUE_TYPE_FILE, {}, {}, {});
    if (default_value)
      result.mutable_expression()->mutable_literal()->mutable_file()->set_name(*default_value);
    result.mutable_media_types()->Assign(media_types.begin(), media_types.end());
    result.set_required(required);
    return result;
  }
};
struct Number {
  std::string id;
  std::string label;
  std::string unit;
  std::optional<double> default_value;
  std::optional<double> min;
  std::optional<double> max;
  operator dokime::Parameter() const {
    auto result = detail::parameter(id, label, VALUE_TYPE_NUMBER, unit, min, max);
    if (default_value)
      result.mutable_expression()->mutable_literal()->set_number(*default_value);
    return result;
  }
};
struct Count {
  std::string id;
  std::string label;
  std::string unit;
  std::optional<std::uint64_t> default_value;
  std::optional<double> min;
  std::optional<double> max;
  operator dokime::Parameter() const {
    auto result = detail::parameter(id, label, VALUE_TYPE_UNSIGNED_INTEGER, unit, min, max);
    if (default_value)
      result.mutable_expression()->mutable_literal()->set_unsigned_integer(*default_value);
    return result;
  }
};
struct Flag {
  std::string id;
  std::string label;
  std::optional<bool> default_value;
  operator dokime::Parameter() const {
    auto result = detail::parameter(id, label, VALUE_TYPE_BOOLEAN, {}, {}, {});
    if (default_value)
      result.mutable_expression()->mutable_literal()->set_boolean(*default_value);
    return result;
  }
};
// Expands Into One Case per Value.
struct Sweep {
  std::string id;
  std::string label;
  std::vector<double> values;
  std::string unit;
  operator dokime::Parameter() const {
    auto result = detail::parameter(id, label, VALUE_TYPE_NUMBER, unit, {}, {});
    auto *array = result.mutable_expression()->mutable_array();
    for (double value : values)
      array->add_values()->mutable_literal()->set_number(value);
    result.mutable_expansion()->set_cartesian(true);
    return result;
  }
};
// One List of Numbers Given to a Single Case.
struct Numbers {
  std::string id;
  std::string label;
  std::vector<double> values;
  std::string unit;
  std::optional<std::uint32_t> min_items;
  std::optional<std::uint32_t> max_items;
  operator dokime::Parameter() const {
    auto result = detail::parameter(id, label, VALUE_TYPE_LIST, unit, {}, {});
    result.set_element_type(VALUE_TYPE_NUMBER);
    auto *list = result.mutable_expression()->mutable_literal()->mutable_list();
    for (double value : values)
      list->add_values()->set_number(value);
    if (min_items)
      result.set_min_items(*min_items);
    if (max_items)
      result.set_max_items(*max_items);
    return result;
  }
};

/* === Templates === */

/* === Public Declarations === */

} // namespace dokime::authoring
