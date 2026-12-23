// SPDX-License-Identifier: Apache-2.0

#pragma once

#include "dokime/values.hpp"
#include <functional>

namespace harmos::plugin {
class Registrar;
}
namespace dokime {
namespace detail {
std::string media_type(const std::filesystem::path &path);
void register_inputs(harmos::plugin::Registrar &registrar, const std::string &identifier, payloads::Suites &suites);
void download_input(const FileValue &input, const std::function<std::string(std::uint64_t)> &read);
} // namespace detail
} // namespace dokime
