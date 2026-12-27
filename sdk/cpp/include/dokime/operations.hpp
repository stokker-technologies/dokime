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
#include "harmos/harmos.hpp"
#include <atomic>
#include <chrono>
#include <cmath>
#include <functional>
#include <map>
#include <memory>
#include <mutex>
#include <set>
#include <type_traits>
#include <typeindex>
#include <vector>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::templates {
enum class HostOperation;
class Observer;
namespace detail {
class Follower;
}
} // namespace dokime::templates

namespace dokime::operations {
class Context;
class Resource {
public:
  virtual ~Resource() = default;
  virtual void open(Context &) {}
  virtual void close() {}
};

class Settings {
public:
  Settings() = default;
  explicit Settings(harmos::SettingValues values) : values_(std::move(values)) {}
  virtual ~Settings() = default;
  const std::vector<harmos::SettingDeclaration> &declarations() const {
    return declarations_;
  }

protected:
  template <class T> struct SettingOptions {
    std::string description{};
    std::optional<T> minimum{};
    std::optional<T> maximum{};
    std::vector<T> choices{};
    bool required = false;
  };
  /// Declares one setting and reads its saved value, as in `setting("Poll Interval", "poll_interval", 0.5s)`.
  template <class T> T setting(std::string label, std::string identifier, T initial, SettingOptions<std::type_identity_t<T>> options = {}) {
    harmos::SettingDeclaration declaration;
    declaration.set_name(identifier);
    declaration.set_title(std::move(label));
    declaration.set_description(std::move(options.description));
    *declaration.mutable_default_() = encode(initial);
    if (options.minimum)
      *declaration.mutable_minimum() = encode(*options.minimum);
    if (options.maximum)
      *declaration.mutable_maximum() = encode(*options.maximum);
    for (const auto &choice : options.choices)
      *declaration.add_choices() = encode(choice);
    declaration.set_required(options.required);
    declarations_.push_back(std::move(declaration));
    if (!values_)
      return initial;
    const auto saved = values_->values().find(identifier);
    if (saved == values_->values().end())
      throw std::invalid_argument("Read Settings: Configure " + identifier + ", Then Retry the Plugin");
    const auto &value = saved->second;
    if (value.value_case() != encode(initial).value_case())
      throw std::invalid_argument("Read Settings: Save the Declared Type for " + identifier + ", Then Retry the Plugin");
    if constexpr (std::is_same_v<T, bool>)
      return value.flag();
    else if constexpr (std::is_same_v<T, std::int64_t>)
      return value.integer();
    else if constexpr (std::is_same_v<T, double>)
      return value.number();
    else if constexpr (std::is_same_v<T, std::string>)
      return value.text();
    else
      return std::chrono::duration<double>(value.duration().seconds()) + std::chrono::nanoseconds(value.duration().nanos());
  }

private:
  std::optional<harmos::SettingValues> values_;
  std::vector<harmos::SettingDeclaration> declarations_;
  static harmos::SettingValue encode(bool value) {
    harmos::SettingValue result;
    result.set_flag(value);
    return result;
  }
  static harmos::SettingValue encode(std::int64_t value) {
    harmos::SettingValue result;
    result.set_integer(value);
    return result;
  }
  static harmos::SettingValue encode(double value) {
    harmos::SettingValue result;
    result.set_number(value);
    return result;
  }
  static harmos::SettingValue encode(const std::string &value) {
    harmos::SettingValue result;
    result.set_text(value);
    return result;
  }
  static harmos::SettingValue encode(std::chrono::duration<double> value);
};
} // namespace dokime::operations

namespace dokime {
using harmos::json;
using harmos::plugin::Lane;

class Plugin;
class Client;
class Registrar {
public:
  void add(templates::HostOperation operation);
  template <class T> void add(T value) {
    catalogs_.push_back([value = std::move(value)](harmos::plugin::Registrar &registrar) {
      registrar.add(value);
    });
  }

private:
  friend class Plugin;
  explicit Registrar(std::vector<std::function<void(harmos::plugin::Registrar &)>> &catalogs) : catalogs_(catalogs) {}
  std::vector<std::function<void(harmos::plugin::Registrar &)>> &catalogs_;
};
namespace detail {
struct ResourceEntry {
  std::mutex gate;
  std::shared_ptr<operations::Resource> value;
};
// The Names a Plugin Stores Its Streams and Records and Serves Its Operations Under, by the Identifiers They State.
struct StoredNames {
  std::unordered_map<std::string, std::string> streams;
  std::unordered_map<std::string, std::string> records;
  std::unordered_map<std::string, std::string> operations;
  // Renames What a Document Reads From This Plugin; Other Plugins' Streams and Records Keep Their Names.
  void qualify(google::protobuf::Message &message) const;
};
struct PluginState {
  Plugin *plugin = nullptr;
  std::atomic_bool closed = false;
  StoredNames names;
  std::set<std::string> secrets;
  std::map<std::type_index, std::shared_ptr<ResourceEntry>> resources;
  std::mutex opened_gate;
  std::vector<std::shared_ptr<operations::Resource>> opened;
  // Host Follows Whose Sampling Period Ended.
  std::mutex follows_gate;
  std::vector<std::uint64_t> ended_follows;
  std::map<std::type_index, std::function<std::shared_ptr<const operations::Settings>(const harmos::SettingValues &)>> settings;
  std::map<std::type_index, std::shared_ptr<const operations::Settings>> snapshots;
  void activate(operations::Context &context);
  void close();
};
} // namespace detail
} // namespace dokime

namespace dokime::operations {
namespace detail {
google::protobuf::Duration encode_duration(std::chrono::duration<double> duration);
}
enum class Visibility {
  Private = harmos::VISIBILITY_PRIVATE,
  Protected = harmos::VISIBILITY_PROTECTED,
  Public = harmos::VISIBILITY_PUBLIC
};
// Attempts and Host-Clock Backoff Between Them; a Maximum Selects Exponential Backoff.
struct RetryPolicy {
  // Includes the First Attempt.
  std::uint32_t total_attempts = 1;
  std::chrono::duration<double> initial{0};
  std::optional<std::chrono::duration<double>> maximum{};
  bool deterministic_jitter = false;
};
// How the Host Bounds and Retries an Operation; Unset Fields Keep the Callee's Declared Values on a Call.
// Retries Take Effect Only on a Replay-Safe Operation; the Host Validates the Policy When the Plugin Registers.
struct OperationPolicy {
  std::optional<std::chrono::duration<double>> timeout{};
  std::optional<std::chrono::duration<double>> attempt_timeout{};
  std::optional<std::chrono::duration<double>> cancellation_timeout{};
  std::optional<RetryPolicy> retries{};
  // One Attempt and No Backoff; the Callee's Declared Timeouts Still Apply.
  static OperationPolicy no_retry() {
    return {.retries = RetryPolicy{.total_attempts = 1}};
  }
};
namespace detail {
inline harmos::OperationPolicy encode_policy(const OperationPolicy &value) {
  harmos::OperationPolicy policy;
  if (value.timeout)
    *policy.mutable_timeout() = encode_duration(*value.timeout);
  if (value.attempt_timeout)
    *policy.mutable_attempt_timeout() = encode_duration(*value.attempt_timeout);
  if (value.cancellation_timeout)
    *policy.mutable_cancellation_timeout() = encode_duration(*value.cancellation_timeout);
  if (value.retries) {
    auto &retries = *policy.mutable_retries();
    retries.set_total_attempts(value.retries->total_attempts);
    if (value.retries->total_attempts > 1)
      *retries.mutable_initial() = encode_duration(value.retries->initial);
    if (value.retries->maximum)
      *retries.mutable_maximum() = encode_duration(*value.retries->maximum);
    retries.set_deterministic_jitter(value.retries->deterministic_jitter);
  }
  return policy;
}
} // namespace detail
template <class Q, class R> struct OperationValue;
template <class Q, class R> class BoundOperation;
/// A credential the operator stores on the host, read with `context.secret`.
struct Secret {
  std::string label;
  std::string identifier;
  bool required = true;
};

class Context {
public:
  virtual ~Context() = default;
  Context(const Context &) = default;
  template <class T = Plugin> T &plugin() const {
    if (!plugin_ || !plugin_->plugin)
      throw std::invalid_argument("Read Plugin State: Call From an Active Plugin Handler");
    return dynamic_cast<T &>(*plugin_->plugin);
  }
  std::uint32_t attempt() const {
    return transport_.attempt;
  }
  void sleep(std::chrono::duration<double> duration);
  std::chrono::system_clock::time_point now();
  std::string cancelled() {
    return transport_.cancelled();
  }
  /// The stored value of a secret this plugin lists.
  std::string secret(const Secret &secret);
  /// Writes a record a template or observer lists, as in `context.record(Trip{.reason = "Overheated"})`; `record` names one
  /// `Trip::named(...)` returned. Outside an execution it reaches every execution capturing at that time.
  template <class T>
    requires std::derived_from<T, templates::Record<T>>
  std::uint64_t record(const T &value, const std::type_identity_t<std::optional<templates::RecordType<T>>> &record = {}) {
    return append_record(stored(record.value_or(T::record())), templates::detail::encode(value));
  }
  template <class T> std::shared_ptr<T> resource() {
    static_assert(std::is_base_of_v<Resource, T>, "Declare Resource: Derive From Resource");
    const auto declared = plugin_->resources.find(typeid(T));
    if (declared == plugin_->resources.end())
      throw std::invalid_argument("Open Resource: Declare the Resource Class on This Plugin");
    const auto &entry = declared->second;
    std::lock_guard lock(entry->gate);
    if (plugin_->closed)
      throw std::invalid_argument("Open Resource: Restart the Deactivated Plugin, Then Retry");
    if (!entry->value) {
      auto value = std::make_shared<T>();
      value->open(*this);
      entry->value = value;
      std::lock_guard opened_lock(plugin_->opened_gate);
      plugin_->opened.push_back(std::move(value));
    }
    return std::static_pointer_cast<T>(entry->value);
  }
  template <class T> const T &settings() const {
    static_assert(std::is_base_of_v<Settings, T>, "Declare Settings: Derive From Settings");
    const auto snapshot = plugin_->snapshots.find(typeid(T));
    if (snapshot == plugin_->snapshots.end())
      throw std::invalid_argument("Read Settings: Declare the Settings Class and Activate the Plugin");
    return *std::static_pointer_cast<const T>(snapshot->second);
  }
  google::protobuf::Struct operation(const std::string &identifier, const google::protobuf::Struct &payload = {},
                                     std::optional<OperationPolicy> policy = {}) {
    return transport_.operation(identifier, payload, policy ? std::optional(detail::encode_policy(*policy)) : std::nullopt);
  }
  template <class Q, class R> BoundOperation<Q, R> operation(const OperationValue<Q, R> &value) {
    return BoundOperation<Q, R>(*this, value);
  }

protected:
  std::uint64_t append_record(const std::string &identity, const std::string &payload);
  // The Execution Its Records Belong To; Operations and Observers Write to Every Execution Capturing at That Time.
  virtual std::string scope() const {
    return {};
  }
  std::string stored(const templates::AnyRecord &record) const;
  Context(harmos::plugin::Context &transport, std::shared_ptr<dokime::detail::PluginState> plugin)
      : transport_(transport), plugin_(std::move(plugin)) {}
  harmos::plugin::Context transport_;
  std::shared_ptr<dokime::detail::PluginState> plugin_;

private:
  friend class dokime::Plugin;
  friend class dokime::templates::Observer;
  friend class dokime::templates::detail::Follower;
  friend struct dokime::detail::PluginState;
  template <class Q, class R> friend struct OperationValue;
  template <class Q, class R> friend class BoundOperation;
};

// An Operation a Plugin Serves, or a Client or Another Operation Calls; Leave the Handler Empty to Only Call It.
template <class Q, class R> struct OperationValue {
  // Served Under the Plugin's Identifier, Which It May Leave Out; a Client States It in Full.
  std::string identifier;
  Visibility visibility = Visibility::Public;
  std::function<R(Context &, Q)> handler{};
  std::optional<OperationPolicy> policy{};
  bool replay_safe = false;
  std::optional<Lane> lane{};

private:
  friend class dokime::Plugin;
  friend class dokime::Client;
  template <class A, class B> friend class BoundOperation;
  auto native(std::shared_ptr<dokime::detail::PluginState> plugin) const {
    std::function<decltype(templates::detail::payload_message<R>())(harmos::plugin::Context &,
                                                                    decltype(templates::detail::payload_message<Q>()))>
        handler;
    if (this->handler)
      handler = [plugin, run = this->handler](harmos::plugin::Context &transport,
                                              decltype(templates::detail::payload_message<Q>()) request) {
        Context context(transport, plugin);
        return templates::detail::pack<R>(run(context, templates::detail::unpack<Q>(request)));
      };
    return harmos::plugin::Operation<decltype(templates::detail::payload_message<Q>()), decltype(templates::detail::payload_message<R>())>(
        identifier, static_cast<harmos::Visibility>(visibility), std::move(handler),
        {.lane = lane, .policy = policy ? std::optional(detail::encode_policy(*policy)) : std::nullopt, .replay_safe = replay_safe});
  }
};
template <class Q, class R> class BoundOperation {
public:
  BoundOperation(Context &context, OperationValue<Q, R> operation)
      : invoke_([context, operation](const Q &request, std::optional<OperationPolicy> policy) mutable {
          // An Operation of This Plugin May Leave Out Its Prefix.
          const auto &served = context.plugin_->names.operations;
          if (const auto found = served.find(operation.identifier); found != served.end())
            operation.identifier = found->second;
          const auto native = operation.native(context.plugin_);
          const auto selected = policy ? std::optional(detail::encode_policy(*policy)) : std::nullopt;
          const auto result = context.transport_.operation(native, templates::detail::pack<Q>(request), selected).get();
          return templates::detail::unpack<R>(result);
        }) {}
  R operator()(const Q &request, std::optional<OperationPolicy> policy = {}) {
    return invoke_(request, std::move(policy));
  }

private:
  friend class dokime::Client;
  explicit BoundOperation(std::function<R(const Q &, std::optional<OperationPolicy>)> invoke) : invoke_(std::move(invoke)) {}
  std::function<R(const Q &, std::optional<OperationPolicy>)> invoke_;
};
} // namespace dokime::operations

/* === Templates === */

/* === Public Declarations === */
