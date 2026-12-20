// SPDX-License-Identifier: Apache-2.0

#pragma once

#include "dokime/values.hpp"
#include <functional>

namespace dokime {
class Registrar;
namespace detail {
void register_inputs(Registrar &registrar, const std::string &identifier, Suites &suites);
void download_input(const FileValue &input, const std::function<std::string(std::uint64_t)> &read);
} // namespace detail
} // namespace dokime
