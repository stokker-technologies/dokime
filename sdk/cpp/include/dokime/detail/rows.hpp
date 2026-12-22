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

#include "dokime/rows.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace harmos::plugin {
// The Library's Observer Constructs Compiled Messages; This One Answers With Messages Built From the Declaration. It Goes Once
// the Library Takes Them.
template <class T> class Observer<dokime::templates::detail::RowMessage<T>> {
public:
  detail::StreamDefinition definition;
  google::protobuf::FileDescriptorSet columns_;
  explicit Observer(const Stream<dokime::templates::detail::RowMessage<T>> &stream) : definition(stream.definition) {
    detail::validate_row(definition.row);
  }
};
} // namespace harmos::plugin

/* === Templates === */

/* === Public Declarations === */
