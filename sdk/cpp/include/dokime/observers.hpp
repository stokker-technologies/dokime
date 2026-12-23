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
#include <chrono>
#include <concepts>
#include <functional>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <typeindex>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/detail/rows.hpp"
#include "dokime/operations.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime::templates {
/// The samples one window call answers: row `i` is due at `start + i * period`, and the call returns exactly `count` rows.
struct SampleWindow {
  std::chrono::sys_time<std::chrono::nanoseconds> start;
  std::chrono::nanoseconds period;
  std::uint64_t count = 0;
};

/// When an observer samples, and which records it may write.
struct ObserverOptions {
  /// The stream it feeds, when not the one its rows declare, as in `.stream = Rail::named("Channel 2", "channel_2")`.
  std::optional<AnyStream> stream{};
  std::chrono::duration<double> interval{1};
  /// A plugin duration setting that replaces `interval`.
  std::string interval_setting{};
  /// A plugin duration setting that replaces the host's window length.
  std::string window_setting{};
  /// The records it writes with `context.record`.
  std::vector<AnyRecord> records{};
};

namespace detail {
template <class T> struct SampledRow {
  using Row = T;
  static constexpr bool window = false;
};
template <class T> struct SampledRow<std::vector<T>> {
  using Row = T;
  static constexpr bool window = true;
};
template <class O>
concept SamplesRow = requires(O &observer, operations::Context &context) { observer.sample(context); };
template <class O>
concept SamplesWindow =
    requires(O &observer, operations::Context &context, const SampleWindow &window) { observer.sample(context, window); };
template <class O> auto sampled(O &observer, operations::Context &context, const SampleWindow &window) {
  if constexpr (SamplesWindow<O>)
    return observer.sample(context, window);
  else {
    static_assert(SamplesRow<O>, "Declare Observer: Write Row sample(operations::Context &), or "
                                 "std::vector<Row> sample(operations::Context &, const SampleWindow &)");
    return observer.sample(context);
  }
}

// The One Observer of a Sampling Period, Shared by Every Execution That Samples in It.
template <class O> struct Sampling {
  std::function<std::unique_ptr<O>()> create;
  std::mutex mutex;
  std::unique_ptr<O> current;
};
SampleWindow window(const harmos::plugin::Window &value);
std::invalid_argument miscounted(const std::string &stream, std::uint64_t due, std::size_t returned);
} // namespace detail

/// Feeds one stream while an execution captures it; a template that lists it gets its stream and records with it.
///
///     class RailObserver {
///     public:
///       Rail sample(operations::Context &) {
///         return {.voltage = supply_.read()};
///       }
///     private:
///       Supply supply_;
///     };
///     const auto rail = Observer::from<RailObserver>({.interval = 50ms});
///
/// Each sampling period creates one instance, whose members hold what the period needs and whose destructor releases it.
class Observer {
public:
  template <class O>
  static Observer from(
      ObserverOptions options = {}, std::function<std::unique_ptr<O>()> create = [] {
        return std::make_unique<O>();
      }) {
    using Sampled =
        detail::SampledRow<decltype(detail::sampled(std::declval<O &>(), std::declval<operations::Context &>(), SampleWindow{}))>;
    using Row = typename Sampled::Row;
    static_assert(std::derived_from<Row, Stream<Row>>, "Declare Observer: Return a Row Derived From Stream<Row>");
    Observer result(options.stream.value_or(Row::stream()), typeid(O));
    if (result.stream_.shape != &detail::shape<Row>())
      throw std::invalid_argument("Declare Observer of " + result.stream_.label + ": Name a Stream of " + detail::shape<Row>().name);
    result.records_ = std::move(options.records);
    result.register_ = [stream = result.stream_, interval = options.interval, interval_setting = std::move(options.interval_setting),
                        window_setting = std::move(options.window_setting), create = std::move(create)](
                           Registrar &registrar, const std::string &identifier, std::shared_ptr<dokime::detail::PluginState> plugin) {
      using Wire = detail::RowMessage<Row>;
      harmos::plugin::Stream<Wire> declared(identifier);
      declared.description(stream.label);
      registrar.add(declared);
      harmos::plugin::Observer<Wire> observer(declared);
      auto &definition = observer.definition;
      *definition.declaration.mutable_interval() = operations::detail::encode_duration(interval);
      definition.declaration.set_interval_setting(interval_setting);
      definition.declaration.set_window_setting(window_setting);
      auto sampling = std::make_shared<detail::Sampling<O>>();
      sampling->create = create;
      const auto sample = [sampling, plugin](harmos::plugin::Context &transport, const SampleWindow &window) {
        std::lock_guard lock(sampling->mutex);
        if (!sampling->current)
          sampling->current = sampling->create();
        operations::Context context(transport, plugin);
        return detail::sampled(*sampling->current, context, window);
      };
      const auto *shape = stream.shape;
      if constexpr (Sampled::window)
        definition.window = [sample, shape, identifier](harmos::plugin::Context &transport, const harmos::plugin::Window &window) {
          const std::vector<Row> rows = sample(transport, detail::window(window));
          if (rows.size() != window.count)
            throw detail::miscounted(identifier, window.count, rows.size());
          auto columns = shape->columns();
          for (const auto &row : rows)
            shape->append(*columns, &row);
          return columns;
        };
      else
        definition.sample = [sample, shape](harmos::plugin::Context &transport) {
          const Row row = sample(transport, {});
          return shape->message(&row);
        };
      definition.sampling->stop = [sampling](harmos::plugin::Context &) {
        std::lock_guard lock(sampling->mutex);
        sampling->current.reset();
      };
      registrar.add(observer);
    };
    return result;
  }

private:
  friend class dokime::Plugin;
  Observer(AnyStream stream, std::type_index type) : stream_(std::move(stream)), type_(type) {}
  AnyStream stream_;
  std::type_index type_;
  std::vector<AnyRecord> records_;
  std::function<void(Registrar &, const std::string &, std::shared_ptr<dokime::detail::PluginState>)> register_;
};

/// What a template's `.streams` lists: a stream another template's observer feeds, the identifier of one another plugin owns, or a
/// stream no observer feeds, which its steps write with `context.sample`.
struct StreamSource {
  // Without a Shape for a Stream Another Plugin Owns, Whose Identifier Stays as Written.
  AnyStream stream;
  StreamSource(const AnyStream &stream) : stream(stream) {}
  StreamSource(std::string identifier) : stream{{}, std::move(identifier), nullptr} {}
  StreamSource(const char *identifier) : StreamSource(std::string(identifier)) {}
};
} // namespace dokime::templates

/* === Templates === */

/* === Public Declarations === */
