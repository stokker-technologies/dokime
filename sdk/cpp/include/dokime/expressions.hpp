/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

// Standard Library Imports
#include <stdexcept>
#include <string>
#include <utility>

// Third Party Imports

// Local Imports
#include "dokime/messages.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

namespace dokime::authoring {

/* === Classes === */

struct Expression {
  DataExpression message;
  Expression at(std::string record_type) const {
    Expression value;
    value.message.set_label(message.label());
    *value.message.mutable_transform()->mutable_input() = message;
    value.message.mutable_transform()->mutable_at()->set_record_type(std::move(record_type));
    return value;
  }
  Expression within_s(double tolerance_s) const {
    if (!message.has_transform() || !message.transform().has_at()) {
      throw std::invalid_argument("Set Within Seconds: Apply at Before within_s");
    }
    Expression value{message};
    value.message.mutable_transform()->mutable_at()->set_within_s(tolerance_s);
    return value;
  }
  Expression detail(std::string name) const {
    Expression value;
    value.message.set_label(message.label());
    *value.message.mutable_transform()->mutable_input() = message;
    value.message.mutable_transform()->set_detail(std::move(name));
    return value;
  }
  Expression aggregate(Aggregate kind) const {
    Expression value;
    value.message.set_label(message.label());
    *value.message.mutable_aggregate()->mutable_input() = message;
    value.message.mutable_aggregate()->set_kind(kind);
    return value;
  }
  Expression percentile(double rank) const {
    Expression value = aggregate(AGGREGATE_PERCENTILE);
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
};

/* === Templates === */

/* === Public Declarations === */

/// A Number Is a Literal Operand.
inline Expression literal(double number) {
  Expression value;
  value.message.mutable_literal()->set_number(number);
  return value;
}

/// Arithmetic Combines Rows; an Aggregate Operand Is One Value Over the Whole Run (`voltage - voltage.median()`).
inline Expression arithmetic(const Expression &left, ArithmeticOperator op, const Expression &right) {
  Expression value;
  value.message.set_label(left.message.label());
  *value.message.mutable_arithmetic()->mutable_left() = left.message;
  value.message.mutable_arithmetic()->set_operator_(op);
  *value.message.mutable_arithmetic()->mutable_right() = right.message;
  return value;
}

inline Expression operator+(const Expression &left, const Expression &right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_ADD, right);
}
inline Expression operator+(const Expression &left, double right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_ADD, literal(right));
}
inline Expression operator+(double left, const Expression &right) {
  return arithmetic(literal(left), ARITHMETIC_OPERATOR_ADD, right);
}
inline Expression operator-(const Expression &left, const Expression &right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_SUBTRACT, right);
}
inline Expression operator-(const Expression &left, double right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_SUBTRACT, literal(right));
}
inline Expression operator-(double left, const Expression &right) {
  return arithmetic(literal(left), ARITHMETIC_OPERATOR_SUBTRACT, right);
}
inline Expression operator*(const Expression &left, const Expression &right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_MULTIPLY, right);
}
inline Expression operator*(const Expression &left, double right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_MULTIPLY, literal(right));
}
inline Expression operator*(double left, const Expression &right) {
  return arithmetic(literal(left), ARITHMETIC_OPERATOR_MULTIPLY, right);
}
inline Expression operator/(const Expression &left, const Expression &right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_DIVIDE, right);
}
inline Expression operator/(const Expression &left, double right) {
  return arithmetic(left, ARITHMETIC_OPERATOR_DIVIDE, literal(right));
}
inline Expression operator/(double left, const Expression &right) {
  return arithmetic(literal(left), ARITHMETIC_OPERATOR_DIVIDE, right);
}

inline Expression field(std::string stream, std::string name) {
  Expression value;
  value.message.mutable_stream()->set_identifier(std::move(stream));
  value.message.mutable_stream()->set_field(std::move(name));
  return value;
}

} // namespace dokime::authoring
