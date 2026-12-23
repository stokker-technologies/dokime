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
#include <chrono>
#include <concepts>
#include <optional>
#include <stdexcept>
#include <string>
#include <type_traits>
#include <utility>

// Third Party Imports

// Local Imports
#include "dokime/values.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::documents {
namespace detail {
namespace wire = dokime::detail::payloads;
}

/// The identifier of a record: `Trip::record()`, or the text another plugin stores it under.
struct RecordName {
  std::string identifier;
  RecordName(std::string identifier) : identifier(std::move(identifier)) {}
  RecordName(const char *identifier) : identifier(identifier) {}
};

/// Keeps the rows a comparison holds for; write one by comparing an expression, as in `Rail::field(&Rail::voltage) > 12.0`.
struct Filter {
  detail::wire::DocumentFilter message;
  // A Comparison Is Not a Yes or No: It Selects Rows When the Host Reads Them.
  explicit operator bool() const = delete;
};

/// A value read from each row, or computed from several; comparing it builds a `Filter`.
struct Expression {
  detail::wire::DataExpression message;
  // The Declared Field Label, Which Names a Plot That States None; the Host Reads Labels From the Frozen Declaration.
  std::string title;

  Expression() = default;
  /// A number is a literal operand.
  Expression(double number) {
    message.mutable_literal()->set_number(number);
  }
  explicit Expression(detail::wire::DataExpression message, std::string title = {})
      : message(std::move(message)), title(std::move(title)) {}
  explicit operator bool() const = delete;

  /// This value under its own label, which wins over the declared one.
  Expression label(std::string label) const {
    auto labelled = message;
    labelled.set_label(label);
    return Expression(std::move(labelled), std::move(label));
  }
  /// The value held when each record was written; `within` leaves out one older than that.
  Expression at(RecordName record, std::optional<std::chrono::duration<double>> within = {}) const {
    if (within && !(within->count() >= 0))
      throw std::invalid_argument("Read Held Value: Set within to Zero or More Seconds");
    auto value = transform();
    auto *at = value.message.mutable_transform()->mutable_at();
    at->set_record_type(std::move(record.identifier));
    if (within)
      at->set_within_s(within->count());
    return value;
  }
  Expression detail(std::string name) const {
    auto value = transform();
    value.message.mutable_transform()->set_detail(std::move(name));
    return value;
  }

  Expression percentile(double rank) const {
    auto value = aggregate(AGGREGATE_PERCENTILE);
    value.message.mutable_aggregate()->set_percentile(rank);
    return value;
  }
  Expression count() const {
    return aggregate(AGGREGATE_COUNT);
  }
  Expression sum() const {
    return aggregate(AGGREGATE_SUM);
  }
  Expression min() const {
    return aggregate(AGGREGATE_MIN);
  }
  Expression max() const {
    return aggregate(AGGREGATE_MAX);
  }
  Expression mean() const {
    return aggregate(AGGREGATE_MEAN);
  }
  Expression std() const {
    return aggregate(AGGREGATE_STDDEV);
  }
  Expression median() const {
    return aggregate(AGGREGATE_MEDIAN);
  }
  Expression rms() const {
    return aggregate(AGGREGATE_RMS);
  }
  Expression first() const {
    return aggregate(AGGREGATE_FIRST);
  }
  Expression last() const {
    return aggregate(AGGREGATE_LAST);
  }

  Filter contains(std::string text) const {
    return compare(FILTER_OPERATOR_CONTAINS, Scalar{std::move(text)});
  }
  Filter exists() const {
    return compare(FILTER_OPERATOR_EXISTS, {});
  }
  Filter compare(FilterOperator op, const std::optional<Scalar> &value) const {
    Filter filter;
    *filter.message.mutable_expression() = message;
    filter.message.set_operator_(op);
    if (value)
      *filter.message.mutable_value() = dokime::detail::encode_scalar(*value);
    return filter;
  }

private:
  Expression aggregate(Aggregate kind) const {
    Expression value;
    value.title = title;
    value.message.set_label(message.label());
    *value.message.mutable_aggregate()->mutable_input() = message;
    value.message.mutable_aggregate()->set_kind(kind);
    return value;
  }
  Expression transform() const {
    Expression value;
    value.title = title;
    value.message.set_label(message.label());
    *value.message.mutable_transform()->mutable_input() = message;
    return value;
  }
};

/* === Templates === */

namespace detail {
// What an Expression Compares With: a Plain Value, Never Another Expression.
template <class V>
concept Operand = !std::same_as<V, Expression> && std::constructible_from<decltype(Scalar::value), const V &>;
template <Operand V> Scalar operand(const V &value) {
  return {decltype(Scalar::value)(value)};
}

/// Arithmetic combines rows; an aggregate operand is one value over the whole run (`voltage - voltage.median()`).
inline Expression arithmetic(const Expression &left, ArithmeticOperator op, const Expression &right) {
  Expression value;
  value.title = left.message.label();
  value.message.set_label(left.message.label());
  *value.message.mutable_arithmetic()->mutable_left() = left.message;
  value.message.mutable_arithmetic()->set_operator_(op);
  *value.message.mutable_arithmetic()->mutable_right() = right.message;
  return value;
}
} // namespace detail

/* === Public Declarations === */

/// One declared field, as `Rail::field(&Rail::voltage)` reads it; `T` is the type of a value it holds.
/// Anything computed from it is a plain `Expression`.
template <class T> struct FieldExpression : Expression {
  explicit FieldExpression(Expression field) : Expression(std::move(field)) {}
};

/// A field of a stream named at run time; read a declared stream's field from its struct, as in `Rail::field(&Rail::voltage)`.
inline Expression field(std::string stream, std::string name) {
  Expression value;
  value.message.mutable_stream()->set_identifier(std::move(stream));
  value.message.mutable_stream()->set_field(std::move(name));
  return value;
}

/// The value a case gives a parameter, by the parameter's identifier.
inline Expression parameter(std::string identifier) {
  Expression value;
  value.message.set_parameter(std::move(identifier));
  return value;
}

inline Expression operator+(const Expression &left, const Expression &right) {
  return detail::arithmetic(left, ARITHMETIC_OPERATOR_ADD, right);
}
inline Expression operator-(const Expression &left, const Expression &right) {
  return detail::arithmetic(left, ARITHMETIC_OPERATOR_SUBTRACT, right);
}
inline Expression operator*(const Expression &left, const Expression &right) {
  return detail::arithmetic(left, ARITHMETIC_OPERATOR_MULTIPLY, right);
}
inline Expression operator/(const Expression &left, const Expression &right) {
  return detail::arithmetic(left, ARITHMETIC_OPERATOR_DIVIDE, right);
}

template <detail::Operand V> Filter operator==(const Expression &left, const V &right) {
  return left.compare(FILTER_OPERATOR_EQ, detail::operand(right));
}
template <detail::Operand V> Filter operator!=(const Expression &left, const V &right) {
  return left.compare(FILTER_OPERATOR_NE, detail::operand(right));
}
template <detail::Operand V> Filter operator>(const Expression &left, const V &right) {
  return left.compare(FILTER_OPERATOR_GT, detail::operand(right));
}
template <detail::Operand V> Filter operator>=(const Expression &left, const V &right) {
  return left.compare(FILTER_OPERATOR_GE, detail::operand(right));
}
template <detail::Operand V> Filter operator<(const Expression &left, const V &right) {
  return left.compare(FILTER_OPERATOR_LT, detail::operand(right));
}
template <detail::Operand V> Filter operator<=(const Expression &left, const V &right) {
  return left.compare(FILTER_OPERATOR_LE, detail::operand(right));
}

} // namespace dokime::documents
