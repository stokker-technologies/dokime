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

#include "dokime/documents.hpp"
#include "dokime/operations.hpp"
#include "dokime/parameters.hpp"
#include "dokime/templates/captures.hpp"
#include "dokime/values.hpp"
#include <chrono>
#include <concepts>
#include <cstdint>
#include <functional>
#include <mutex>
#include <optional>
#include <stdexcept>
#include <typeindex>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Declarations === */

namespace dokime::detail {
std::string mutation_identity(std::optional<std::string> request_id);
/// One step of a frozen case by its identifier within the case, or the only one `operation` runs.
std::string frozen_step(const TestCase &test_case, const std::string &template_id, const std::string &step,
                        const std::string &operation = {});
} // namespace dokime::detail

namespace dokime::templates {
/// When the rows of `context.sample` were taken.
struct SampleTimes {
  /// The time from one row to the next; only a single row does without it.
  std::chrono::nanoseconds interval{};
  /// The first row's time. Without it the last row lands now, or the first follows the stream's last sample if that is later.
  std::optional<std::chrono::sys_time<std::chrono::nanoseconds>> start{};
};
struct Environment {
  std::uint32_t backend_pid;
  bool in_step;
};
/// The operator cancelled a prompt; the step fails, without another attempt, unless it catches this.
class PromptCancelled : public harmos::OperationError {
public:
  explicit PromptCancelled(const std::string &label);
};
class Context;
struct Template;
struct HostRoot;
enum class HostOperation;

namespace detail {
struct Resources {
  std::once_flag inputs;
  std::mutex mutex;
  TestCase test_case;
  std::unordered_map<std::type_index, std::shared_ptr<void>> values;
};
struct Executions {
  std::mutex mutex;
  std::unordered_map<std::string, std::shared_ptr<Resources>> values;
  std::shared_ptr<Resources> open(const std::string &execution);
  void close(const std::string &execution);
  void clear();
};
template <auto Method> struct Call;

// A Whole Number Converts Exactly or Not at All.
template <class T> T number(const Value &value) {
  if constexpr (std::floating_point<T>) {
    if (value.has_exact())
      return static_cast<T>((value.exact().negative() ? -1 : 1) * std::stod(value.exact().numerator()) /
                            std::stod(value.exact().denominator()));
    if (value.has_number())
      return static_cast<T>(value.number());
    if (value.has_integer())
      return static_cast<T>(value.integer());
    if (value.has_unsigned_integer())
      return static_cast<T>(value.unsigned_integer());
  } else {
    if (value.has_integer() && std::in_range<T>(value.integer()))
      return static_cast<T>(value.integer());
    if (value.has_unsigned_integer() && std::in_range<T>(value.unsigned_integer()))
      return static_cast<T>(value.unsigned_integer());
    // A Total Past 64 Bits Travels as a Fraction Over One.
    if (value.has_exact() || value.has_integer() || value.has_unsigned_integer())
      throw std::overflow_error("Read Statistics: The Number Does Not Fit Its Type");
  }
  throw std::runtime_error("Read Statistics: Missing Payload");
}
} // namespace detail

/// The number types a stream field can hold.
template <class T>
concept Numeric = std::floating_point<T> || (std::integral<T> && !std::same_as<T, bool>);

/// One field's values summarized; what the field itself holds keeps its type, so a whole number stays exact.
template <Numeric T> struct FieldStatistics {
  std::uint64_t count;
  T min;
  T max;
  T first;
  T last;
  double mean;
  double stddev;
  /// Exact when a step is named; over a whole run that is still open, an estimate within one histogram bin, as are the
  /// percentiles.
  double median;
  double p05;
  double p95;
  double p99;

  explicit FieldStatistics(const dokime::Statistics &read)
      : count(read.count()), min(detail::number<T>(read.min())), max(detail::number<T>(read.max())), first(detail::number<T>(read.first())),
        last(detail::number<T>(read.last())), mean(detail::number<double>(read.mean())), stddev(read.stddev()),
        median(detail::number<double>(read.median())), p05(detail::number<double>(read.p05())), p95(detail::number<double>(read.p95())),
        p99(detail::number<double>(read.p99())), sum_(read.sum()) {}

  /// The exact total of a whole-number field, 64 bits wide; a larger one throws `std::overflow_error`.
  auto sum() const {
    if constexpr (std::floating_point<T>)
      return detail::number<double>(sum_);
    else if constexpr (std::signed_integral<T>)
      return detail::number<std::int64_t>(sum_);
    else
      return detail::number<std::uint64_t>(sum_);
  }

private:
  Value sum_;
};

class Context : public operations::Context {
  Context(harmos::plugin::Context &transport, TestCase test_case, std::string item, std::shared_ptr<detail::Resources> resources,
          std::shared_ptr<const detail::Bindings> bindings = {}, std::shared_ptr<dokime::detail::PluginState> plugin = {});

public:
  using operations::Context::operation;
  std::optional<Termination> termination() const {
    return termination_;
  }
  const std::string &execution() const {
    return transport_.scope();
  }
  const std::string &item() const {
    return item_;
  }
  std::uint32_t attempt() const {
    return transport_.attempt;
  }
  std::string resolve(const Declaration &declaration) const;
  template <auto Method> std::string resolve() const {
    Declaration declaration(detail::method_name<Method>());
    declaration.key = detail::Member<Method>::key;
    return resolve(declaration);
  }
  void log(std::string text, Severity severity = SEVERITY_INFO);
  void progress(std::uint64_t completed, std::uint64_t total, std::string label = {});
  void traceability(std::string identifier, Value value, std::string label = {}, std::string source = {}, std::string unit = {},
                    std::string section = {});
  /// Adds a section, or one card, to the execution's document while it runs.
  void document(const documents::Section &part, std::string section = {});
  void document(const documents::Card &part, std::string section = {});
  /// Attaches bytes or a file, as in `context.artifact("scope/burst-01.png", path, {.caption = "Load Step at 5 A"})`. The
  /// folder comes from the name.
  Artifact artifact(const std::string &name, const ArtifactContent &content, const ArtifactOptions &options = {});
  /// Adds a note to this execution, written by the plugin.
  Note note(const std::string &text);
  /// Copies the selected files once, as they are now, into artifacts under `output`.
  CaptureResult copy(const Source &source, const std::string &output);
  /// Appends each selected file's new bytes to one growing artifact, as in `context.stream(source, "logs", {.interval = 500ms})`.
  Capture stream(const Source &source, const std::string &output, const CaptureOptions &options = {});
  /// Copies every new or changed file whole, keeping one artifact per file with its latest version.
  Capture mirror(const Source &source, const std::string &output, const CaptureOptions &options = {});
  Environment environment();
  /// Opens a form with the values it holds and returns it as submitted; `description` replaces the form's own. Throws
  /// `PromptCancelled` when the operator cancels it.
  template <detail::Form P> P prompt(const P &form, std::optional<std::string> description = {}) {
    auto declared = P::definition();
    if (description)
      declared.description = std::move(*description);
    if (!declared.identifier)
      declared.identifier = build_identifier(detail::type_name<P>());
    return ParametersCodec<P>::read(submit(declared, ParametersCodec<P>::ask(form)), true);
  }
  /// Asks a question and returns the choice taken, empty without choices. Throws `PromptCancelled` when the operator cancels it.
  std::string prompt(const std::string &question, const std::vector<std::string> &choices = {});
  /// Writes samples this step already holds to a stream its template lists and no observer feeds, as in
  /// `context.sample(waveform, {.interval = 1us})`; `stream` names one `Waveform::named(...)` returned. A long call is sent in
  /// parts; one that is cut short keeps the samples already accepted.
  template <class T>
  void sample(const std::vector<T> &rows, const SampleTimes &times = {},
              const std::type_identity_t<std::optional<StreamType<T>>> &stream = {}) {
    append_samples(stream.value_or(T::stream()), rows.size(), times, [&rows](std::size_t index) -> const void * {
      return &rows[index];
    });
  }
  template <class T> class RecordsQuery {
  public:
    T last();
    std::uint64_t count();

  private:
    friend class Context;
    RecordsQuery(Context &context, std::string record, std::string step)
        : context_(context), record_(std::move(record)), step_(std::move(step)) {}
    CapturedRecordSelection selection() const;
    Context &context_;
    std::string record_;
    std::string step_;
  };
  /// The records of one type this execution holds, as in `context.records<Trip>()`; a step handler, as in
  /// `context.records<Trip, &SweepTestTemplate::sweep>()`, keeps the ones that step wrote.
  template <class T, auto Method = nullptr> RecordsQuery<T> records(const std::optional<RecordType<T>> &record = {}) {
    return RecordsQuery<T>(*this, stored(record.value_or(T::record())), step<Method>());
  }
  /// The records of one of several steps a method runs, by its identifier, as in `context.records<Trip>("channel_2")`.
  template <class T> RecordsQuery<T> records(const std::string &step, const std::optional<RecordType<T>> &record = {}) {
    return RecordsQuery<T>(*this, stored(record.value_or(T::record())), frozen_step(step));
  }
  /// The samples this execution saved of one stream.
  class SamplesSelection {
  public:
    std::uint64_t count() const;

  private:
    friend class Context;
    SamplesSelection(Context &context, std::string stream, std::string step)
        : context_(context), stream_(std::move(stream)), step_(std::move(step)) {}
    Context &context_;
    std::string stream_;
    std::string step_;
  };
  /// The samples of one stream, as in `context.samples<Rail>().count()`; a step narrows them as it does `records`.
  template <class T, auto Method = nullptr> SamplesSelection samples(const std::optional<StreamType<T>> &stream = {}) {
    return SamplesSelection(*this, stored_stream(stream.value_or(T::stream()).identifier), step<Method>());
  }
  template <class T> SamplesSelection samples(const std::string &step, const std::optional<StreamType<T>> &stream = {}) {
    return SamplesSelection(*this, stored_stream(stream.value_or(T::stream()).identifier), frozen_step(step));
  }
  /// Statistics over one captured field, as in `context.statistics(Rail::field(&Rail::voltage))`; a step narrows them the same
  /// way. A field without values is refused: ask `samples` for the count where a stream may be empty.
  /// While the run is open, the median and percentiles of the whole run are estimates within one histogram bin; the rest is exact.
  template <auto Method = nullptr, Numeric T> FieldStatistics<T> statistics(const documents::FieldExpression<T> &field) {
    return FieldStatistics<T>(statistics_of(field, step<Method>()));
  }
  template <Numeric T> FieldStatistics<T> statistics(const documents::FieldExpression<T> &field, const std::string &step) {
    return FieldStatistics<T>(statistics_of(field, frozen_step(step)));
  }

private:
  friend class dokime::Plugin;
  friend class Capture;
  friend struct Template;
  template <auto Method> friend struct detail::Call;

  std::string scope() const override {
    return execution();
  }
  template <auto Method> std::string step() const {
    if constexpr (std::is_null_pointer_v<decltype(Method)>)
      return {};
    else
      return frozen_step(detail::method_name<Method>(), resolve<Method>());
  }
  std::string frozen_step(const std::string &step, const std::string &operation = {}) const;
  std::string stored_stream(const std::string &identifier) const;
  Statistics statistics_of(const documents::Expression &field, const std::string &step);
  void append_samples(const AnyStream &stream, std::size_t count, const SampleTimes &times,
                      const std::function<const void *(std::size_t)> &row);
  template <class T> std::shared_ptr<T> instance() {
    std::lock_guard lock(resources_->mutex);
    auto &instance = resources_->values[typeid(T)];
    if (!instance) {
      auto created = std::make_shared<T>();
      if constexpr (detail::Parameterized<T>)
        created->parameters = ParametersCodec<decltype(T::parameters)>::read(test_case_.parameters(), true);
      instance = std::move(created);
    }
    return std::static_pointer_cast<T>(instance);
  }
  template <class Q, class R>
  harmos::plugin::Call<R> operation(const harmos::plugin::Operation<Q, R> &operation, const Q &request,
                                    std::optional<harmos::OperationPolicy> policy = {}) {
    return transport_.operation(operation, request, std::move(policy));
  }
  template <class Q, class R>
  harmos::plugin::Watching<R> watch(const harmos::plugin::Operation<Q, R> &operation, const Q &request, std::size_t max_item_bytes) {
    return transport_.watch(operation, request, max_item_bytes);
  }

  friend struct HostBackendResource;
  friend struct HostContentResource;
  friend struct HostContentArtifactsResource;
  friend struct HostDocumentsResource;
  friend struct HostEvidenceResource;
  friend struct HostEvidenceLogsResource;
  friend struct HostEvidenceNotesResource;
  friend struct HostEvidenceRecordsResource;
  friend struct HostEvidenceSamplesResource;
  friend struct HostEvidenceTraceabilityResource;
  friend struct HostExecutionsResource;
  friend struct HostExecutionsProgressResource;
  friend struct HostFilesResource;
  friend struct HostFilesCapturesResource;
  friend struct HostFilesFollowsResource;
  friend struct HostFilesUploadsResource;
  friend struct HostInvocationsResource;
  friend struct HostOperationsResource;
  friend struct HostPluginsResource;
  friend struct HostPluginsSettingsResource;
  friend struct HostPluginsStateResource;
  friend struct HostPromptsResource;
  friend struct HostSecretsResource;
  friend struct HostTimeResource;
  HostRoot host();
  std::uint32_t interval_ms(const std::string &output, const CaptureOptions &options);
  std::optional<Termination> termination_;
  TestCase test_case_;
  std::string item_;
  std::shared_ptr<detail::Resources> resources_;
  std::shared_ptr<const detail::Bindings> bindings_;
  detail::Values submit(const Prompt &form, const std::vector<dokime::detail::payloads::Parameter> &fields);
  dokime::plugin::PromptsCreateResponse ask(dokime::detail::payloads::PromptDefinition definition);
};
} // namespace dokime::templates

#include "dokime/_generated/host.hpp"

namespace dokime::templates {
template <class T> CapturedRecordSelection Context::RecordsQuery<T>::selection() const {
  CapturedRecordSelection selection;
  if (!step_.empty())
    selection.mutable_scope()->set_step_id(step_);
  return selection;
}
template <class T> T Context::RecordsQuery<T>::last() {
  const auto response = context_.host().evidence.records.list(record_, {}, {}, selection(), false);
  if (!response.has_last())
    throw std::invalid_argument("Read Last Record: Append a Matching Record Before Reading It");
  return detail::read<T>(response.last().payload());
}
template <class T> std::uint64_t Context::RecordsQuery<T>::count() {
  return context_.host().evidence.records.list(record_, {}, {}, selection(), false).count();
}
} // namespace dokime::templates
