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

#include "dokime/templates/context.hpp"
#include <stdexcept>

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Declarations === */

namespace dokime::templates {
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
  std::optional<File> file(const std::string &identifier) const {
    return File::read(message, identifier, false);
  }

private:
  std::shared_ptr<const detail::Bindings> bindings_;
  std::vector<Step> steps_;
  std::vector<Criterion> criteria_;
};
// A Record Type a Template Writes.
struct TemplateRecord {
  template <class T> TemplateRecord(Record<T> record) : declaration(std::move(record)) {
    contract.set_message(decltype(detail::payload_message<T>())::descriptor()->full_name());
    message = [](Registrar &registrar) {
      registrar.add(harmos::plugin::Descriptor<decltype(detail::payload_message<T>())>{});
    };
  }

private:
  friend class dokime::Plugin;
  Declaration declaration;
  RecordContract contract;
  std::function<void(Registrar &)> message;
};
// A Stream a Template Captures Through One of Its Observers.
struct TemplateStream {
  template <class T> TemplateStream(Observer<T> observer) : declaration(observer.stream) {
    register_ = [observer = std::move(observer)](Registrar &registrar, std::shared_ptr<const detail::Bindings> bindings,
                                                 std::shared_ptr<detail::Executions> executions,
                                                 std::shared_ptr<dokime::detail::PluginState> plugin) {
      harmos::plugin::Stream<decltype(detail::payload_message<T>())> stream(bindings->identifiers.at(observer.stream.key));
      if (observer.stream.label.find_first_not_of(" \t") == std::string::npos)
        throw std::invalid_argument("Declare Stream " + bindings->identifiers.at(observer.stream.key) + ": Give It a Label");
      stream.description(observer.stream.label);
      registrar.add(stream);
      harmos::plugin::Observer<decltype(detail::payload_message<T>())> value(
          stream, [executions, bindings, plugin, sample = observer.sample](harmos::plugin::Context &transport) {
            auto resources = executions->open(transport.scope());
            TestCase test_case;
            {
              std::lock_guard lock(resources->mutex);
              test_case = resources->test_case;
            }
            Context context(transport, std::move(test_case), {}, resources, bindings, plugin);
            return detail::pack<T>(sample(context));
          });
      value.every(observer.interval);
      if (!observer.interval_setting.empty())
        value.interval_setting(observer.interval_setting);
      if (!observer.window_setting.empty())
        value.window_setting(observer.window_setting);
      registrar.add(value);
    };
  }
  template <class T, class C> TemplateStream(WindowObserver<T, C> observer) : declaration(observer.stream) {
    register_ = [observer = std::move(observer)](Registrar &registrar, std::shared_ptr<const detail::Bindings> bindings,
                                                 std::shared_ptr<detail::Executions> executions,
                                                 std::shared_ptr<dokime::detail::PluginState> plugin) {
      harmos::plugin::Stream<decltype(detail::payload_message<T>())> stream(bindings->identifiers.at(observer.stream.key));
      if (observer.stream.label.find_first_not_of(" \t") == std::string::npos)
        throw std::invalid_argument("Declare Stream " + bindings->identifiers.at(observer.stream.key) + ": Give It a Label");
      stream.description(observer.stream.label);
      registrar.add(stream);
      auto value = harmos::plugin::Observer<decltype(detail::payload_message<T>())>::template window<C>(
          stream, [executions, bindings, plugin, sample = observer.sample](harmos::plugin::Context &transport,
                                                                           const harmos::plugin::Window &window) {
            auto resources = executions->open(transport.scope());
            TestCase test_case;
            {
              std::lock_guard lock(resources->mutex);
              test_case = resources->test_case;
            }
            Context context(transport, std::move(test_case), {}, resources, bindings, plugin);
            const sampling::Window selected{window.start, window.period, window.count, window.sequence};
            return sample(context, selected);
          });
      value.every(observer.interval);
      if (!observer.interval_setting.empty())
        value.interval_setting(observer.interval_setting);
      if (!observer.window_setting.empty())
        value.window_setting(observer.window_setting);
      registrar.add(value);
    };
  }

private:
  friend class dokime::Plugin;
  Declaration declaration;
  std::function<void(Registrar &, std::shared_ptr<const detail::Bindings>, std::shared_ptr<detail::Executions>,
                     std::shared_ptr<dokime::detail::PluginState>)>
      register_;
};
// The Members a Template Composes; Template::from<T> Takes Them as Named Fields.
struct TemplateOptions {
  std::optional<std::string> identifier{};
  std::vector<Parameter> parameters{};
  std::optional<Document> execution_document{};
  std::optional<Document> cycle_document{};
  std::vector<Step> steps{};
  std::vector<Criterion> criteria{};
  std::vector<TemplateRecord> records{};
  std::vector<TemplateStream> streams{};
  std::vector<PromptDeclaration> prompts{};
};
struct Template : Declaration {
  std::type_index type{typeid(void)};
  std::vector<Parameter> parameters;
  std::optional<Document> execution_document;
  std::optional<Document> cycle_document;
  std::vector<Step> steps;
  std::vector<Criterion> criteria;
  std::vector<TemplateRecord> records;
  std::vector<TemplateStream> streams;
  std::vector<PromptDeclaration> prompts;
  std::function<void(Context &)> initialize;
  std::function<void(Context &)> cleanup;
  std::function<void(Case &, const google::protobuf::Map<std::string, Value> &)> materialize;
  Template(std::string name, std::string label = {}, std::optional<std::string> identifier = {})
      : Declaration(std::move(name), std::move(label), std::move(identifier)) {}
  template <class T> static Template from(std::string label = {}, TemplateOptions options = {}) {
    static_assert(std::is_base_of_v<TestTemplate, T>, "Declare Template: Derive the Author Class From TestTemplate");
    Template value(detail::type_name<T>(), std::move(label), std::move(options.identifier));
    value.type = typeid(T);
    value.parameters = std::move(options.parameters);
    value.execution_document = std::move(options.execution_document);
    value.cycle_document = std::move(options.cycle_document);
    value.steps = std::move(options.steps);
    value.criteria = std::move(options.criteria);
    value.records = std::move(options.records);
    value.streams = std::move(options.streams);
    value.prompts = std::move(options.prompts);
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
namespace detail {
void bind_documents(Template &value, TestCaseTemplate &definition, const std::unordered_map<std::string, std::string> &streams);
} // namespace detail
} // namespace dokime::templates
