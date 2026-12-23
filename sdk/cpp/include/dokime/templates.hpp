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
#include <stdexcept>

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
// Names a Step's Identifier, Policy and Replay Safety; Retries Take Effect Only When It Is Replay Safe.
struct StepOptions {
  std::optional<std::string> identifier{};
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  bool repeatable = false;
};
struct Step : Declaration {
  std::function<void(Context &)> run;
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  bool repeatable = false;
  Step(std::string name, std::string label, std::function<void(Context &)> run, StepOptions options = {})
      : Declaration(std::move(name), std::move(label), std::move(options.identifier)), run(std::move(run)),
        policy(std::move(options.policy)), replay_safe(options.replay_safe), repeatable(options.repeatable) {}
  template <auto Method> static Step method(std::string label, StepOptions options = {}) {
    Step value(
        detail::method_name<Method>(), std::move(label),
        [](Context &context) {
          auto instance = context.instance<decltype(detail::member_owner(Method))>();
          ((*instance).*Method)(context);
        },
        std::move(options));
    value.key = detail::Member<Method>::key;
    return value;
  }
};
// Names a Criterion's Identifier, Policy and Replay Safety.
struct CriterionOptions {
  std::optional<std::string> identifier{};
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
};
struct Criterion : Declaration {
  std::function<bool(Context &)> evaluate;
  std::optional<operations::OperationPolicy> policy{};
  bool replay_safe = false;
  Criterion(std::string name, std::string label, std::function<bool(Context &)> evaluate, CriterionOptions options = {})
      : Declaration(std::move(name), std::move(label), std::move(options.identifier)), evaluate(std::move(evaluate)),
        policy(std::move(options.policy)), replay_safe(options.replay_safe) {}
  template <auto Method> static Criterion method(std::string label, CriterionOptions options = {}) {
    Criterion value(
        detail::method_name<Method>(), std::move(label),
        [](Context &context) {
          auto instance = context.instance<decltype(detail::member_owner(Method))>();
          return ((*instance).*Method)(context);
        },
        std::move(options));
    value.key = detail::Member<Method>::key;
    return value;
  }
};
class Case {
public:
  Case(std::shared_ptr<const detail::Bindings> bindings, const std::vector<Step> &steps, const std::vector<Criterion> &criteria);
  void step(const Step &step, std::string label, std::optional<std::string> identifier = {});
  void criterion(const Criterion &criterion, std::string label, std::optional<std::string> identifier = {});
  TestCase message;

private:
  std::shared_ptr<const detail::Bindings> bindings_;
  std::vector<Step> steps_;
  std::vector<Criterion> criteria_;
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
  /// Streams it captures that no observer listed here feeds.
  std::vector<StreamSource> streams{};
  std::vector<PromptDeclaration> prompts{};
};
struct Template : Declaration {
  std::type_index type{typeid(void)};
  TemplateOptions members;
  std::vector<dokime::detail::payloads::Parameter> parameters;
  std::function<void(Context &)> initialize;
  std::function<void(Context &)> cleanup;
  std::function<void(Case &)> materialize;
  Template(std::string name, std::string label = {}, std::optional<std::string> identifier = {})
      : Declaration(std::move(name), std::move(label), std::move(identifier)) {}
  template <class T> static Template from(std::string label = {}, TemplateOptions options = {}) {
    static_assert(std::is_base_of_v<TestTemplate, T>, "Declare Template: Derive the Author Class From TestTemplate");
    Template value(detail::type_name<T>(), std::move(label), std::move(options.identifier));
    value.type = typeid(T);
    value.members = std::move(options);
    value.parameters = ParametersCodec<typename detail::ParametersOf<T>::Type>::declare();
    if constexpr (requires(T &instance, Case &test_case) { instance.materialize(test_case); })
      value.materialize = [](Case &test_case) {
        T instance;
        if constexpr (detail::Parameterized<T>)
          instance.parameters = ParametersCodec<decltype(T::parameters)>::read(test_case.message.parameters(), false);
        instance.materialize(test_case);
      };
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
