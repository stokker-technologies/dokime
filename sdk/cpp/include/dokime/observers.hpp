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
#include <tuple>
#include <type_traits>
#include <typeindex>
#include <utility>
#include <vector>
// Third Party Imports

// Local Imports
#include "dokime/operations.hpp"
#include "dokime/rows.hpp"
#include "dokime/templates/file_observers.hpp"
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
  /// The streams it feeds, one for each row `sample` returns, when not the ones its rows declare, as in
  /// `.streams = {Rail::named("Channel 2", "channel_2")}`.
  std::vector<AnyStream> streams{};
  std::chrono::duration<double> interval{1};
  /// A plugin duration setting that replaces `interval`.
  std::string interval_setting{};
  /// A plugin duration setting that replaces the host's window length.
  std::string window_setting{};
  /// The records it writes with `context.record`.
  std::vector<AnyRecord> records{};
  /// Ends the execution at the first failed sample, which otherwise stays a gap while sampling goes on.
  bool strict = false;
};

namespace detail {
// One Part of a Sample: a Row, a Row That May Be Missing, or Any Number of Rows.
template <class T> struct Part {
  using Row = T;
  static void each(const T &value, const auto &take) {
    take(value);
  }
};
template <class T> struct Part<std::optional<T>> {
  using Row = T;
  static void each(const std::optional<T> &value, const auto &take) {
    if (value)
      take(*value);
  }
};
template <class T> struct Part<std::vector<T>> {
  using Row = T;
  static void each(const std::vector<T> &value, const auto &take) {
    for (const auto &row : value)
      take(row);
  }
};
// What a Sample Returns: One Part, or a Tuple of Them for Streams Read Together.
template <class... P> struct Parts {
  using Tuple = std::tuple<P...>;
  static_assert((std::derived_from<typename Part<P>::Row, Stream<typename Part<P>::Row>> && ...),
                "Declare Observer: Return Rows Derived From Stream<Row>");
  static std::vector<AnyStream> streams() {
    return {Part<P>::Row::stream()...};
  }
};
template <class... P> struct Parts<std::tuple<P...>> : Parts<P...> {};
template <class O>
concept SamplesRow = requires(O &observer, operations::Context &context) { observer.sample(context); };
template <class O>
concept SamplesWindow =
    requires(O &observer, operations::Context &context, const SampleWindow &window) { observer.sample(context, window); };
template <class O> auto sampled(O &observer, operations::Context &context, const SampleWindow &window) {
  if constexpr (FollowsText<O> || FollowsBytes<O>)
    return Following::sample(observer, context);
  else if constexpr (SamplesWindow<O>)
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
// The Streams an Observer Names, or the Ones Its Rows Declare.
std::vector<AnyStream> named(std::vector<AnyStream> streams, std::vector<AnyStream> declared);
} // namespace detail

/// Feeds its streams while an execution captures them; a template that lists it gets its streams and records with it.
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
/// One read that fills several streams returns their rows together, as in `std::tuple<Rail, Heatsink> sample(...)`; there a
/// `std::optional<Rail>` may answer no row, and a `std::vector<Rail>` any number of them.
///
/// Each sampling period creates one instance, whose members hold what the period needs and whose destructor releases it.
class Observer {
public:
  template <class O>
  static Observer from(
      ObserverOptions options = {}, std::function<std::unique_ptr<O>()> create = [] {
        return std::make_unique<O>();
      }) {
    using Sampled = decltype(detail::sampled(std::declval<O &>(), std::declval<operations::Context &>(), SampleWindow{}));
    using Parts = detail::Parts<Sampled>;
    auto declared = Parts::streams();
    if constexpr (detail::FollowsText<O>) {
      if (!options.streams.empty())
        throw std::invalid_argument("Declare Text Observer " + O::identifier() +
                                    ": State Its Static label() and identifier(), Not .streams");
      static_cast<void>(TextObserver<O>::compiled());
      declared = {O::stream()};
      options.records.insert(options.records.begin(), O::matches());
    } else if constexpr (detail::FollowsBytes<O>)
      detail::follow_one_file(detail::type_name<O>(), O::source());
    else
      static_assert(!std::derived_from<O, detail::Follower>, "Declare Text Observer: Derive It From TextObserver<Itself>");
    Observer result(detail::named(std::move(options.streams), std::move(declared)), typeid(O));
    result.records_ = std::move(options.records);
    options.streams = result.streams_;
    result.register_ = [options = std::move(options), create = std::move(create)](Registrar &registrar,
                                                                                  const std::vector<std::string> &identifiers,
                                                                                  std::shared_ptr<dokime::detail::PluginState> plugin) {
      const auto &stream = options.streams.front();
      const auto *shape = stream.shape;
      const auto interval = operations::detail::encode_duration(options.interval);
      auto sampling = std::make_shared<detail::Sampling<O>>();
      sampling->create = create;
      const auto sample = [sampling, plugin](harmos::plugin::Context &transport, const SampleWindow &window) {
        std::lock_guard lock(sampling->mutex);
        if (!sampling->current)
          sampling->current = sampling->create();
        operations::Context context(transport, plugin);
        return detail::sampled(*sampling->current, context, window);
      };
      const auto stop = [sampling](harmos::plugin::Context &) {
        std::lock_guard lock(sampling->mutex);
        sampling->current.reset();
      };
      harmos::plugin::DynamicObserver observer{.id = identifiers.front(),
                                               .row = shape->row,
                                               .description = stream.label,
                                               .interval = interval,
                                               .interval_setting = options.interval_setting,
                                               .window_setting = options.window_setting,
                                               .on_stop = stop,
                                               .strict = options.strict};
      if constexpr (detail::SamplesWindow<O>) {
        static_assert(std::same_as<Sampled, std::vector<typename detail::Part<Sampled>::Row>>,
                      "Declare Observer: Answer a Window With std::vector<Row>");
        observer.window = [sample, shape](harmos::plugin::Context &transport, const harmos::plugin::Window &window) {
          auto columns = shape->columns();
          for (const auto &row : sample(transport, detail::window(window)))
            shape->append(*columns, &row);
          return columns;
        };
        registrar.add(observer);
      } else if constexpr (std::derived_from<Sampled, Stream<Sampled>>) {
        observer.sample = [sample, shape](harmos::plugin::Context &transport) {
          const Sampled row = sample(transport, {});
          return shape->message(&row);
        };
        registrar.add(observer);
      } else {
        harmos::plugin::Collection collection{.interval = interval,
                                              .interval_setting = options.interval_setting,
                                              .window_setting = options.window_setting,
                                              .on_stop = stop,
                                              .strict = options.strict};
        for (std::size_t index = 0; index < identifiers.size(); ++index)
          collection.streams.push_back({identifiers[index], options.streams[index].shape->row, options.streams[index].label});
        collection.observer = [sample, identifiers, streams = options.streams](harmos::plugin::Context &transport) {
          std::vector<harmos::plugin::CollectionRow> rows;
          std::apply(
              [&, index = std::size_t{0}]<class... P>(const P &...parts) mutable {
                (..., (detail::Part<P>::each(parts,
                                             [&](const auto &row) {
                                               rows.emplace_back(identifiers[index], *streams[index].shape->message(&row));
                                             }),
                       ++index));
              },
              typename Parts::Tuple(sample(transport, {})));
          return rows;
        };
        registrar.add(collection);
      }
    };
    return result;
  }

private:
  friend class dokime::Plugin;
  Observer(std::vector<AnyStream> streams, std::type_index type) : streams_(std::move(streams)), type_(type) {}
  std::vector<AnyStream> streams_;
  std::type_index type_;
  std::vector<AnyRecord> records_;
  std::function<void(Registrar &, const std::vector<std::string> &, std::shared_ptr<dokime::detail::PluginState>)> register_;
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
