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

#include "dokime/observers.hpp"
#include "dokime/templates/context.hpp"
#include <cmath>
#include <concepts>
#include <cstdint>
#include <stdexcept>
#include <tuple>
#include <variant>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Declarations === */

namespace dokime::templates {
/// The base of a test template, whose steps and criteria are its methods. A member named `parameters` holds what its case states:
///
///     class SweepTestTemplate : public TestTemplate {
///     public:
///       SweepParameters parameters;
///       void sweep(Context &context);
///     };
class TestTemplate {};
namespace detail {
/// What a method takes after its context; one that takes nothing more has them all.
template <class... A> struct Arguments {
  std::optional<std::tuple<A...>> values;
  Arguments() {
    if constexpr (sizeof...(A) == 0)
      values.emplace();
  }
  Arguments(A... values)
    requires(sizeof...(A) > 0)
      : values(std::tuple<A...>(std::move(values)...)) {}
};
template <class R, class T, class... A> Arguments<std::decay_t<A>...> member_arguments(R (T::*)(Context &, A...));
template <auto Method> struct Call {
  using Stated = decltype(member_arguments(Method));
  Stated arguments;
  auto operator()(Context &context) const {
    auto instance = context.instance<decltype(member_owner(Method))>();
    return std::apply(
        [&](const auto &...values) {
          return ((*instance).*Method)(context, values...);
        },
        arguments.values.value());
  }
};
} // namespace detail
// Names a Step's Identifier, Policy and Replay Safety; Retries Take Effect Only When It Is Replay Safe. A Method That Takes More Than Its
// Context Reads It From `.arguments`, as in `.arguments = {2}`, So Several Steps Share One Method.
template <class A = detail::Arguments<>> struct StepOptions {
  std::optional<std::string> identifier{};
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  bool repeatable = false;
  A arguments{};
};
struct Step : Declaration {
  std::function<void(Context &)> run;
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  bool repeatable = false;
  // Whether Every Argument Its Method Takes Is Stated.
  bool complete = true;
  Step(std::string name, std::string label, std::function<void(Context &)> run, StepOptions<> options = {})
      : Declaration(std::move(name), std::move(label), std::move(options.identifier)), run(std::move(run)),
        policy(std::move(options.policy)), replay_safe(options.replay_safe), repeatable(options.repeatable) {}
  template <auto Method> static Step method(std::string label, StepOptions<typename detail::Call<Method>::Stated> options = {}) {
    Step value(detail::method_name<Method>(), std::move(label), detail::Call<Method>{options.arguments},
               {std::move(options.identifier), std::move(options.policy), options.replay_safe, options.repeatable});
    value.complete = options.arguments.values.has_value();
    value.key = detail::Member<Method>::key;
    return value;
  }
};
// Names a Criterion's Identifier, Policy and Replay Safety. A Method That Takes More Than Its
// Context Reads It From `.arguments`, as in `.arguments = {2}`, So Several Criteria Share One Method.
template <class A = detail::Arguments<>> struct CriterionOptions {
  std::optional<std::string> identifier{};
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  A arguments{};
};
/// What a check holds: a number, text, true or false, or a datetime.
struct CheckValue {
  Scalar scalar;
  template <class V>
    requires(!std::same_as<V, CheckValue> && (std::integral<V> || std::constructible_from<decltype(Scalar::value), const V &>))
  CheckValue(const V &value) {
    if constexpr (!std::integral<V> || std::same_as<V, bool>)
      scalar.value = value;
    else if constexpr (std::is_signed_v<V>)
      scalar.value = static_cast<std::int64_t>(value);
    else
      scalar.value = static_cast<std::uint64_t>(value);
  }
};
/// A value a criterion judged, as in `Check{.label = "Ripple", .value = ripple, .max = 20.0, .unit = "mV"}` or
/// `Check{.label = "Firmware", .value = version, .equals = "1.4.2"}`. Limits are inclusive, numbers compare exactly, and a value that
/// is not a number fails.
struct Check {
  std::string label{};
  CheckValue value{std::nan("")};
  std::optional<CheckValue> min{};
  std::optional<CheckValue> max{};
  std::optional<CheckValue> equals{};
  std::string unit{};
};
/// What a criterion's method returns: pass or fail as a `bool`, one `Check`, or a `std::vector<Check>`.
struct CriterionAnswer {
  std::variant<bool, std::vector<Check>> value;
  template <std::same_as<bool> B> CriterionAnswer(B passed) : value(passed) {}
  CriterionAnswer(Check check) : value(std::vector<Check>{std::move(check)}) {}
  CriterionAnswer(std::vector<Check> checks) : value(std::move(checks)) {}
};
struct Criterion : Declaration {
  std::function<CriterionAnswer(Context &)> evaluate;
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  // Whether Every Argument Its Method Takes Is Stated.
  bool complete = true;
  Criterion(std::string name, std::string label, std::function<CriterionAnswer(Context &)> evaluate, CriterionOptions<> options = {})
      : Declaration(std::move(name), std::move(label), std::move(options.identifier)), evaluate(std::move(evaluate)),
        policy(std::move(options.policy)), replay_safe(options.replay_safe) {}
  template <auto Method> static Criterion method(std::string label, CriterionOptions<typename detail::Call<Method>::Stated> options = {}) {
    Criterion value(detail::method_name<Method>(), std::move(label), detail::Call<Method>{options.arguments},
                    {std::move(options.identifier), std::move(options.policy), options.replay_safe});
    value.complete = options.arguments.values.has_value();
    value.key = detail::Member<Method>::key;
    return value;
  }
};
/// What one case runs; a part left out stays as the template declares it. A template that picks it from its parameters returns it
/// from `materialize`, which runs when the case is created and again when it runs:
///
///     Case materialize() {
///       return {.steps = {{Step::method<&SweepTestTemplate::measure>("Channel 2", {.identifier = "channel_2", .arguments = {2}})}}};
///     }
struct Case {
  std::optional<std::vector<Step>> steps{};
  std::optional<std::vector<Criterion>> criteria{};
  std::optional<std::vector<StreamSource>> streams{};
};
/// What a template composes, apart from its label.
struct TemplateOptions {
  std::optional<std::string> identifier{};
  std::optional<documents::Document> execution_document{};
  std::optional<documents::Document> cycle_document{};
  std::vector<Step> steps{};
  std::vector<Criterion> criteria{};
  /// Every execution captures their streams and may hold their records; `streams` and `records` need not repeat them.
  std::vector<Observer> observers{};
  /// The records its steps write, as in `.records = {LoadPoint::record()}`.
  std::vector<AnyRecord> records{};
  /// Streams it captures that no observer listed here feeds; its steps write one of its own rows that no observer feeds at all.
  std::vector<StreamSource> streams{};
  std::vector<PromptDeclaration> prompts{};
};
struct Template : Declaration {
  std::type_index type{typeid(void)};
  TemplateOptions members;
  std::vector<dokime::detail::payloads::Parameter> parameters;
  std::function<void(Context &)> initialize;
  std::function<void(Context &)> cleanup;
  std::function<Case(const TestCase &)> materialize;
  Template(std::string name, std::string label = {}, std::optional<std::string> identifier = {})
      : Declaration(std::move(name), std::move(label), std::move(identifier)) {}
  template <class T> static Template from(std::string label = {}, TemplateOptions options = {}) {
    static_assert(std::is_base_of_v<TestTemplate, T>, "Declare Template: Derive the Author Class From TestTemplate");
    Template value(detail::type_name<T>(), std::move(label), std::move(options.identifier));
    value.type = typeid(T);
    value.members = std::move(options);
    value.parameters = ParametersCodec<typename detail::ParametersOf<T>::Type>::declare();
    if constexpr (requires { &T::materialize; }) {
      static_assert(requires(T &instance) { Case(instance.materialize()); }, "Declare Template: Return a Case From materialize()");
      value.materialize = [](const TestCase &test_case) {
        T instance;
        if constexpr (detail::Parameterized<T>)
          instance.parameters = ParametersCodec<decltype(T::parameters)>::read(test_case.parameters(), false);
        return Case(instance.materialize());
      };
    }
    if constexpr (requires(T &instance, Context &context) { instance.initialize(context); })
      value.initialize = [](Context &context) {
        context.instance<T>()->initialize(context);
      };
    if constexpr (requires(T &instance, Context &context) { instance.cleanup(context); })
      value.cleanup = [](Context &context) {
        context.instance<T>()->cleanup(context);
      };
    return value;
  }
};
} // namespace dokime::templates
