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
#include <functional>
#include <map>
#include <memory>
#include <typeindex>

// Third Party Imports

// Local Imports
#include "dokime/configuration.hpp"
#include "dokime/plugin.hpp"
#include "dokime/values.hpp"
#include "harmos/harmos.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime {
namespace detail {
struct ClientState;
struct CaseState;
struct CycleState;
struct ExecutionState;
struct RegistrationState;
struct ProgressState;
struct EvidenceRows;
std::string invoke_public(const std::shared_ptr<ClientState> &client, const std::string &identifier, const std::string &fingerprint,
                          const std::string &payload);
} // namespace detail
/// Which evidence to read: a declared stream or record, or the identifier another plugin stores one under.
struct EvidenceName {
  std::string identifier;
  // Whether the Execution's Own Plugin Declares It, and So Stores It Under Its Name.
  bool declared = false;
  EvidenceName(const templates::AnyStream &stream) : identifier(stream.identifier), declared(true) {}
  EvidenceName(const templates::AnyRecord &record) : identifier(record.identifier), declared(true) {}
  EvidenceName(std::string identifier) : identifier(std::move(identifier)) {}
  EvidenceName(const char *identifier) : identifier(identifier) {}
};
class Client;
class Plugins;
class RegisteredPlugin;
class Cases;
class Case;
class Cycles;
class Cycle;
class Executions;
class Execution;
template <class T> class RecordsQuery;
template <class T> class SamplesQuery;

class ProgressStream {
public:
  ProgressStream(ProgressStream &&) noexcept;
  ProgressStream &operator=(ProgressStream &&) noexcept;
  ProgressStream(const ProgressStream &) = delete;
  ~ProgressStream();
  std::optional<Progress> next();
  void close();

private:
  friend class Execution;
  explicit ProgressStream(std::unique_ptr<detail::ProgressState> state);
  std::unique_ptr<detail::ProgressState> state_;
};
class Case {
public:
  const std::string &identifier() const;
  const std::string &label() const;
  const std::string &suite() const;
  const std::string &template_id() const;
  std::map<std::string, Scalar> parameters();
  Case &refresh();

private:
  friend class Cases;
  friend class Cycle;
  friend class Execution;
  explicit Case(std::shared_ptr<detail::CaseState> state);
  std::shared_ptr<detail::CaseState> state_;
};
/// Which registration of a template to create cases of, when more than one plugin or suite holds it.
struct CaseOptions {
  std::optional<std::string> plugin{};
  std::optional<std::string> suite{};
  std::optional<std::string> request_id{};
};
class Cases {
public:
  /// Creates one case per parameters value, as in `create<SweepTestTemplate>({{.nominal = 12.0}, {.nominal = 24.0}})`.
  template <class T>
  std::vector<Case> create(const std::vector<typename templates::detail::ParametersOf<T>::Type> &cases, CaseOptions options = {}) {
    using Codec = templates::ParametersCodec<typename templates::detail::ParametersOf<T>::Type>;
    std::vector<Values> stated;
    for (const auto &value : cases)
      stated.push_back(Codec::write(value));
    return create_type(typeid(T), stated, std::move(options));
  }
  /// Creates the cases the template's own defaults and sweeps decide.
  template <class T> std::vector<Case> create(CaseOptions options = {}) {
    return create_type(typeid(T), {{}}, std::move(options));
  }
  /// Creates cases of a template this program does not hold, one per map of values by parameter identifier; an empty map leaves
  /// its defaults and sweeps to decide.
  std::vector<Case> create(const std::string &template_id, const std::string &plugin, const std::string &suite,
                           const std::vector<std::map<std::string, Scalar>> &cases, std::optional<std::string> request_id = {});
  Case get(const std::string &identifier, const std::string &cycle = "");

private:
  friend class Client;
  explicit Cases(std::shared_ptr<detail::ClientState> client);
  using Values = std::vector<std::pair<std::string, Value>>;
  std::vector<Case> create_type(std::type_index type, const std::vector<Values> &cases, CaseOptions options);
  std::vector<Case> send(const std::string &template_id, const std::string &plugin, const std::string &suite,
                         const std::vector<Values> &cases, std::optional<std::string> request_id);
  std::shared_ptr<detail::ClientState> client_;
};
class Cycle {
public:
  const std::string &identifier() const;
  const std::string &label() const;
  bool sealed() const;
  Execution execution(const Case &test_case, std::optional<std::string> request_id = {});
  Cycle &refresh();
  void seal(std::optional<std::string> request_id = {});
  std::vector<std::uint8_t> evidence();
  Note note(const std::string &text, std::optional<std::string> request_id = {});
  /// Attaches bytes or a file; its folder comes from the name.
  Artifact artifact(const std::string &name, const ArtifactContent &content, const ArtifactOptions &options = {},
                    std::optional<std::string> request_id = {});

private:
  friend class Client;
  friend class Cycles;
  friend class Execution;
  explicit Cycle(std::shared_ptr<detail::CycleState> state);
  std::shared_ptr<detail::CycleState> state_;
};
class Cycles {
public:
  Cycle get(const std::string &identifier);
  std::vector<Cycle> list(const std::string &text = "", int page_size = 0);

private:
  friend class Client;
  explicit Cycles(std::shared_ptr<detail::ClientState> client);
  std::shared_ptr<detail::ClientState> client_;
};
class Execution {
public:
  const std::string &identifier() const;
  Cycle cycle() const;
  Case test_case() const;
  Execution &refresh();
  void start(std::optional<std::string> request_id = {});
  ProgressStream watch();
  ProgressStream run(std::optional<std::string> request_id = {});
  void stop(std::optional<std::string> request_id = {});
  /// The result so far; an execution that has not ended has none yet and is refused.
  Outcome outcome();
  Outcome seal(std::optional<std::string> request_id = {});
  std::vector<std::uint8_t> evidence();
  Note note(const std::string &text, std::optional<std::string> request_id = {});
  /// Attaches bytes or a file; its folder comes from the name.
  Artifact artifact(const std::string &name, const ArtifactContent &content, const ArtifactOptions &options = {},
                    std::optional<std::string> request_id = {});
  /// The records of one type, as in `execution.records<Trip>()`; `record` names one `Trip::named(...)` returned or another plugin's, and
  /// `step` keeps what one step of its case wrote, as in `"channel_2"`.
  template <class T> RecordsQuery<T> records(const std::optional<EvidenceName> &record = {}, const std::string &step = "");
  /// The samples of one stream, as in `execution.samples<Rail>()`; `stream` names one `Rail::named(...)` returned or another plugin's.
  template <class T>
  SamplesQuery<T> samples(const std::optional<EvidenceName> &stream = {}, const std::vector<std::string> &fields = {},
                          std::pair<std::optional<std::chrono::sys_time<std::chrono::nanoseconds>>,
                                    std::optional<std::chrono::sys_time<std::chrono::nanoseconds>>>
                              between = {});

private:
  friend class Cycle;
  friend class Executions;
  template <class T> friend class RecordsQuery;
  template <class T> friend class SamplesQuery;
  explicit Execution(std::shared_ptr<detail::ExecutionState> state);
  std::string stored(const EvidenceName &name) const;
  std::string frozen_step(const std::string &step) const;
  std::shared_ptr<detail::ExecutionState> state_;
};
class Executions {
public:
  Execution get(const std::string &identifier);
  std::vector<Execution> list(const std::string &cycle = "", const std::string &template_id = "", const std::string &state = "",
                              int page_size = 0);

private:
  friend class Client;
  explicit Executions(std::shared_ptr<detail::ClientState> client);
  std::shared_ptr<detail::ClientState> client_;
};
class RegisteredPlugin {
public:
  const std::string &identifier() const;
  std::string label() const;
  std::string version() const;
  std::string state() const;
  RegisteredPlugin &refresh();
  void unregister();
  void wait();

private:
  friend class Plugins;
  friend class Client;
  explicit RegisteredPlugin(std::shared_ptr<detail::RegistrationState> state);
  std::shared_ptr<detail::RegistrationState> state_;
};
class Plugins {
  friend class Plugin;

public:
  template <class T> RegisteredPlugin register_plugin(T plugin, std::optional<std::string> address = {}) {
    static_assert(std::is_base_of_v<Plugin, T>, "Register Plugin: Supply a Product Plugin Author Class");
    return register_owned(std::make_shared<T>(std::move(plugin)), std::move(address));
  }
  RegisteredPlugin get(const std::string &identifier);

private:
  friend class Client;
  explicit Plugins(std::shared_ptr<detail::ClientState> client);
  RegisteredPlugin register_owned(std::shared_ptr<Plugin> plugin, std::optional<std::string> address);
  std::shared_ptr<detail::ClientState> client_;
};
class Client {
public:
  Client(Client &&) noexcept;
  Client &operator=(Client &&) noexcept;
  Client(const Client &) = delete;
  ~Client();
  Plugins plugins() const;
  Cases cases() const;
  Cycles cycles() const;
  Executions executions() const;
  Cycle cycle(const std::string &label, std::optional<std::string> request_id = {});
  template <class Q, class R> operations::BoundOperation<Q, R> operation(const operations::OperationValue<Q, R> &value) {
    harmos::plugin::Plugin description("contract", "0.0.0");
    description.add([&value](harmos::plugin::Registrar &registrar) {
      registrar.add(value.native({}));
    });
    const auto contract = description.declarations().operations(0);
    const auto client = state_;
    const auto configured_policy = value.policy.has_value();
    return operations::BoundOperation<Q, R>(
        [client, contract, configured_policy](const Q &request, std::optional<operations::OperationPolicy> policy) {
          if (policy || configured_policy) {
            harmos::model::Failure failure;
            failure.set_classification(harmos::CLASSIFICATION_REFUSED);
            failure.set_code("host_capability_required");
            failure.set_message("The Host Has No Client Invocation Policy Contract");
            failure.set_action("Publish the Product Invocation Policy Contract and Regenerate Bindings");
            failure.set_operation("invocations.create");
            throw harmos::OperationError(std::move(failure));
          }
          const auto message = templates::detail::pack<Q>(request);
          const auto result = detail::invoke_public(client, contract.id(), contract.fingerprint(), message.SerializeAsString());
          return templates::detail::decode<R>(result);
        });
  }
  void on_prompt(std::function<PromptAnswer(const PromptQuestion &)> handler);
  /// Runs one case to its seal in a cycle of its own, as in `run<LoadSweepTestTemplate>({.loads = {0.0, 1.0}})`, and returns the sealed
  /// execution. A prompt without a prepared answer stops the run and throws; a template with several cases needs `run_all`.
  template <class T> Execution run(const typename templates::detail::ParametersOf<T>::Type &parameters, Answers answers = {}) {
    return run_one(cases().create<T>(std::vector{parameters}), std::move(answers));
  }
  template <class T> Execution run(Answers answers = {}) {
    return run_one(cases().create<T>(), std::move(answers));
  }
  /// Runs every case one after another in one cycle and returns their sealed executions in case order.
  template <class T>
  std::vector<Execution> run_all(const std::vector<typename templates::detail::ParametersOf<T>::Type> &cases, Answers answers = {}) {
    return run_cases(this->cases().create<T>(cases), std::move(answers));
  }
  template <class T> std::vector<Execution> run_all(Answers answers = {}) {
    return run_cases(cases().create<T>(), std::move(answers));
  }
  void close();

private:
  Execution run_one(const std::vector<Case> &cases, Answers answers);
  std::vector<Execution> run_cases(const std::vector<Case> &cases, Answers answers);
  friend Client connect(ConnectionSettings);
  explicit Client(std::shared_ptr<detail::ClientState> state);
  std::shared_ptr<detail::ClientState> state_;
};
Client connect(ConnectionSettings settings = {});
} // namespace dokime

/* === Templates === */

/* === Public Declarations === */
