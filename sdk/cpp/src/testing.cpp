/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
#include <stdexcept>
#include <string>
#include <utility>

// Third Party Imports
#ifdef _WIN32
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#include <cerrno>
#include <csignal>
#include <cstdlib>
#include <fcntl.h>
#include <filesystem>
#include <sstream>
#include <sys/prctl.h>
#include <sys/wait.h>
#include <system_error>
#include <unistd.h>
#endif

// Local Imports
#include "dokime/testing.hpp"

using std::runtime_error;
using std::string;

/* === Macros === */

/* === Constants === */

namespace {
constexpr const char *missing =
    "Start Test Host: Put the dokime Command on PATH; Install It as https://github.com/stokker-technologies/dokime#install Describes";

/* === Types === */

/* === Classes === */

#ifdef _WIN32
class Handle {
public:
  Handle() = default;
  Handle(const Handle &) = delete;
  Handle &operator=(const Handle &) = delete;
  ~Handle() {
    close();
  }
  HANDLE get() const {
    return value_;
  }
  HANDLE *out() {
    return &value_;
  }
  void close() {
    if (value_)
      CloseHandle(std::exchange(value_, nullptr));
  }

private:
  HANDLE value_ = nullptr;
};
#endif
} // namespace

namespace dokime::testing {
// `dokime server --throwaway` With Its Input and Output on Pipes; It Ends When Its Input Closes.
class TestHost::Process {
public:
  Process();
  Process(const Process &) = delete;
  Process &operator=(const Process &) = delete;
  ~Process() {
    stop();
  }
  // Its First Line, Empty When It Ends Without One.
  string line() {
    string result;
    for (char next = 0; read(next) && next != '\n';)
      if (next != '\r')
        result += next;
    return result;
  }
  // Ends It and Returns Its Exit Code.
  int stop();

private:
  bool read(char &next);
  int code_ = 0;
#ifdef _WIN32
  Handle job_, process_, input_, output_;
#else
  int process_ = -1, input_ = -1, output_ = -1;
#endif
};

/* === Public Functions === */

TestHost::TestHost() : process_(std::make_unique<Process>()) {
  const auto endpoint = process_->line();
  if (endpoint.empty())
    throw runtime_error("Start Test Host: dokime Ended With Exit Code " + std::to_string(process_->stop()) +
                        "; Its Message Is Above, and One Older Than This SDK Needs an Update");
  ConnectionSettings settings;
  settings.remote = endpoint;
  client_ = std::make_unique<Client>(connect(settings));
}

TestHost::~TestHost() {
  try {
    close();
  } catch (...) {
  }
}

Client &TestHost::client() {
  if (!client_)
    throw runtime_error("Use Test Host: Call client() Before close()");
  return *client_;
}

void TestHost::close() {
  // The Process Ends Here Even When Closing the Client Throws.
  const auto process = std::move(process_);
  const auto client = std::move(client_);
  if (client)
    client->close();
  if (const auto code = process ? process->stop() : 0; code != 0)
    throw runtime_error("Stop Test Host: dokime Ended With Exit Code " + std::to_string(code) + "; Its Message Is Above");
}

/* === Private Functions === */

#ifdef _WIN32
TestHost::Process::Process() {
  const auto check = [](bool done, const char *action) {
    if (!done)
      throw runtime_error("Start Test Host: " + string(action) + " Failed With Windows Error " + std::to_string(GetLastError()));
  };
  // Only the Host's Own Pipe Ends Are Inherited, or Its Input Would Never Close.
  Handle input, output;
  check(CreatePipe(input.out(), input_.out(), nullptr, 0), "Open Its Input");
  check(CreatePipe(output_.out(), output.out(), nullptr, 0), "Open Its Output");
  check(SetHandleInformation(input.get(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT), "Share Its Input");
  check(SetHandleInformation(output.get(), HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT), "Share Its Output");

  // Windows Closes the Job With This Process, However It Ends, and the Job Ends the Host.
  *job_.out() = CreateJobObjectW(nullptr, nullptr);
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
  check(job_.get() && SetInformationJobObject(job_.get(), JobObjectExtendedLimitInformation, &limits, sizeof(limits)), "Prepare Its Job");

  STARTUPINFOW start{};
  start.cb = sizeof(start);
  start.dwFlags = STARTF_USESTDHANDLES;
  start.hStdInput = input.get();
  start.hStdOutput = output.get();
  start.hStdError = GetStdHandle(STD_ERROR_HANDLE);
  wchar_t command[] = L"dokime server --throwaway --stop-on-input-end";
  PROCESS_INFORMATION started{};
  if (!CreateProcessW(nullptr, command, nullptr, nullptr, TRUE, CREATE_NO_WINDOW | CREATE_SUSPENDED, nullptr, nullptr, &start, &started)) {
    check(GetLastError() == ERROR_FILE_NOT_FOUND, "Launch dokime");
    throw runtime_error(missing);
  }
  Handle thread;
  *thread.out() = started.hThread;
  *process_.out() = started.hProcess;
  if (!AssignProcessToJobObject(job_.get(), process_.get())) {
    const auto error = GetLastError();
    TerminateProcess(process_.get(), 1);
    SetLastError(error);
    check(false, "Join Its Job");
  }
  ResumeThread(thread.get());
}

bool TestHost::Process::read(char &next) {
  DWORD count = 0;
  return ReadFile(output_.get(), &next, 1, &count, nullptr) && count == 1;
}

int TestHost::Process::stop() {
  if (process_.get()) {
    input_.close();
    WaitForSingleObject(process_.get(), INFINITE);
    DWORD code = 0;
    GetExitCodeProcess(process_.get(), &code);
    code_ = static_cast<int>(code);
    process_.close();
  }
  return code_;
}
#else
TestHost::Process::Process() {
  // Everything That Allocates Happens Before the Fork; Its Child May Only Make System Calls.
  string command;
  const auto *path = std::getenv("PATH");
  std::istringstream folders(path ? path : "");
  for (string folder; command.empty() && std::getline(folders, folder, ':');)
    if (const auto candidate = std::filesystem::path(folder) / "dokime"; access(candidate.c_str(), X_OK) == 0)
      command = candidate.string();
  if (command.empty())
    throw runtime_error(missing);
  string server = "server", throwaway = "--throwaway", ending = "--stop-on-input-end";
  char *arguments[] = {command.data(), server.data(), throwaway.data(), ending.data(), nullptr};

  int input[2], output[2];
  if (pipe2(input, O_CLOEXEC) != 0)
    throw std::system_error(errno, std::generic_category(), "Start Test Host: Open Its Input");
  if (pipe2(output, O_CLOEXEC) != 0) {
    const auto error = errno;
    ::close(input[0]);
    ::close(input[1]);
    throw std::system_error(error, std::generic_category(), "Start Test Host: Open Its Output");
  }
  const auto parent = getpid();
  process_ = fork();
  if (process_ == 0) {
    // The Host Ends With the Thread That Started It; One That Is Already Gone Sends No Signal.
    prctl(PR_SET_PDEATHSIG, SIGTERM);
    if (getppid() == parent && dup2(input[0], STDIN_FILENO) >= 0 && dup2(output[1], STDOUT_FILENO) >= 0)
      execv(command.c_str(), arguments);
    _exit(127);
  }
  const auto error = errno;
  ::close(input[0]);
  ::close(output[1]);
  input_ = input[1];
  output_ = output[0];
  if (process_ < 0) {
    ::close(input_);
    ::close(output_);
    throw std::system_error(error, std::generic_category(), "Start Test Host: Launch dokime");
  }
}

bool TestHost::Process::read(char &next) {
  ssize_t count = 0;
  do
    count = ::read(output_, &next, 1);
  while (count < 0 && errno == EINTR);
  return count == 1;
}

int TestHost::Process::stop() {
  if (process_ > 0) {
    ::close(input_);
    int status = 0;
    while (waitpid(process_, &status, 0) < 0 && errno == EINTR)
      ;
    ::close(output_);
    code_ = WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
    process_ = -1;
  }
  return code_;
}
#endif
} // namespace dokime::testing
