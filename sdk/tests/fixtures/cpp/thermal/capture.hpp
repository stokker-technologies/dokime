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

#include "dokime/dokime.hpp"

/* === Public Declarations === */

/// The capture scenarios every SDK's test plugin declares, so the host tests hold all of them to one table of results.
dokime::Suite capture_suite();
