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
  Expression scale(double factor) const {
    Expression value;
    value.message.set_label(message.label());
    *value.message.mutable_transform()->mutable_input() = message;
    value.message.mutable_transform()->set_scale(factor);
    return value;
  }
  Expression offset(double offset) const {
    Expression value;
    value.message.set_label(message.label());
    *value.message.mutable_transform()->mutable_input() = message;
    value.message.mutable_transform()->set_offset(offset);
    return value;
  }
  Expression aggregate(Aggregate kind) const {
    Expression value;
    value.message.set_label(message.label());
    *value.message.mutable_aggregate()->mutable_input() = message;
    value.message.mutable_aggregate()->set_kind(kind);
    return value;
  }
  Expression mean() const {
    return aggregate(AGGREGATE_MEAN);
  }
  Expression std() const {
    return aggregate(AGGREGATE_STDDEV);
  }
};

/* === Templates === */

/* === Public Declarations === */

inline Expression field(std::string stream, std::string name) {
  Expression value;
  value.message.mutable_stream()->set_identifier(std::move(stream));
  value.message.mutable_stream()->set_field(std::move(name));
  return value;
}

} // namespace dokime::authoring
