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

#include "dokime/client.hpp"
#include <memory>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::testing {
/// An empty host for one test, as in `dokime::testing::TestHost host;`. Link `Dokime::Testing` for it.
///
/// The installed `dokime` command serves it from a temporary folder with credentials of its own and deletes the folder when it closes.
/// The host ends with the test, also when the test is killed. On Linux it ends with the thread that started it.
class TestHost {
public:
  TestHost();
  TestHost(const TestHost &) = delete;
  TestHost &operator=(const TestHost &) = delete;
  /// Closes the host and drops any failure; call `close()` to see one.
  ~TestHost();
  Client &client();
  void close();

private:
  class Process;
  // The Client Goes First, While Its Host Still Answers.
  std::unique_ptr<Process> process_;
  std::unique_ptr<Client> client_;
};
} // namespace dokime::testing

/* === Templates === */

/* === Public Declarations === */
