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

#include "dokime/configuration.hpp"
#include "dokime/templates.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Declarations === */

namespace dokime::authoring {
struct TraceabilityEntry {
  std::string identifier;
  Value value;
  std::string label;
  std::string unit;
  std::string section;
};
} // namespace dokime::authoring

namespace dokime {
using harmos::LaneDeclaration;

struct DeclarationDescription {
  std::string identifier;
  std::string label;
};
struct TemplateDescription : DeclarationDescription {
  std::vector<DeclarationDescription> steps;
};
struct SuiteDescription : DeclarationDescription {
  std::vector<TemplateDescription> templates;
};
struct RecordDescription : DeclarationDescription {
  std::string message;
};
struct OperationDescription {
  std::string identifier;
  std::string request;
  std::string response;
  operations::Visibility visibility;
  std::string lane;
};
struct PluginDescription : DeclarationDescription {
  std::string version;
  std::vector<SuiteDescription> suites;
  std::vector<RecordDescription> records;
  std::vector<Prompt> prompts;
  std::vector<OperationDescription> operations;
  std::vector<LaneDeclaration> lanes;
};
// The Members a Suite Composes; Suite::from<T> Takes Them as Named Fields.
struct SuiteOptions {
  std::optional<std::string> identifier{};
  std::vector<templates::Template> templates{};
};
struct Suite : templates::Declaration {
  std::vector<templates::Template> templates;
  Suite(std::string name, std::vector<templates::Template> templates, std::string label = {}, std::optional<std::string> identifier = {})
      : templates::Declaration(std::move(name), std::move(label), std::move(identifier)), templates(std::move(templates)) {}
  template <class T> static Suite from(std::string label = {}, SuiteOptions options = {}) {
    static_assert(std::is_base_of_v<Suite, T>, "Declare Suite: Derive the Author Class From dokime::Suite");
    return Suite(templates::detail::type_name<T>(), std::move(options.templates), std::move(label), std::move(options.identifier));
  }
};

class Plugin;
using FailureMapper = std::function<std::optional<harmos::OperationError>(std::exception_ptr)>;
using TraceabilityHandler = std::function<std::vector<authoring::TraceabilityEntry>(operations::Context &)>;
// A Record Type the Plugin Writes Outside Any Template.
struct PluginRecord {
  template <class T> PluginRecord(templates::Record<T> record);

private:
  friend class Plugin;
  std::function<void(Plugin &)> apply;
};
// An Operation the Plugin Serves.
struct PluginOperation {
  template <class Q, class R> PluginOperation(operations::OperationValue<Q, R> operation);

private:
  friend class Plugin;
  std::function<void(Plugin &)> apply;
};
// A Settings Class the Plugin Reads; Name It With PluginSettings::of<T>().
struct PluginSettings {
  template <class T> static PluginSettings of();

private:
  friend class Plugin;
  std::function<void(Plugin &)> apply;
};
// A Resource Class the Plugin Opens Once per Activation; Name It With PluginResource::of<T>().
struct PluginResource {
  template <class T> static PluginResource of();

private:
  friend class Plugin;
  std::function<void(Plugin &)> apply;
};
// Plugin Metadata and Members, Apart From the Identifier and Version.
struct PluginContents {
  std::optional<std::string> label;
  std::string description;
  std::vector<std::string> tags;
  std::map<std::string, Scalar> attributes;
  std::vector<Suite> suites;
  std::vector<Lane> lanes;
  std::vector<PluginRecord> records;
  std::vector<PluginOperation> operations;
  std::vector<PluginSettings> settings;
  std::vector<PluginResource> resources;
  SecretsDeclarations secrets;
  FailureMapper failure;
  TraceabilityHandler traceability{};
};

class Plugin {
public:
  Plugin(std::string identifier, std::string version, PluginContents contents = {});
  virtual void initialize(operations::Context &) {}
  virtual void finalize(operations::Context &) {}
  PluginDescription describe() const;
  virtual ~Plugin() {
    if (plugin_ && plugin_->plugin == this)
      plugin_->plugin = nullptr;
  }
  Plugin(Plugin &&other) noexcept;
  Plugin(const Plugin &) = delete;
  Plugin &operator=(const Plugin &) = delete;
  template <class T> static Plugin from(std::string version, PluginContents contents = {}, std::optional<std::string> identifier = {}) {
    static_assert(std::is_base_of_v<Plugin, T>, "Declare Plugin: Derive the Author Class From dokime::Plugin");
    const auto name = templates::detail::type_name<T>();
    if (!contents.label)
      contents.label = templates::build_label(name);
    return Plugin(templates::build_identifier(name, std::move(identifier), {}, true), std::move(version), std::move(contents));
  }
  const std::string &identifier() const {
    return metadata_.identifier();
  }
  void serve();

private:
  friend struct PluginRecord;
  friend struct PluginOperation;
  friend struct PluginSettings;
  friend struct PluginResource;
  friend class operations::Context;
  harmos::Declarations declarations() const;
  void suite(Suite suite);
  template <class T> void resource() {
    static_assert(std::is_base_of_v<operations::Resource, T>, "Declare Resource: Derive From Resource");
    if (!plugin_->resources.emplace(typeid(T), std::make_shared<detail::ResourceEntry>()).second)
      throw std::invalid_argument("Declare Resources: List Each Class Once");
  }
  template <class T> void settings() {
    static_assert(std::is_base_of_v<operations::Settings, T>, "Declare Settings: Derive From Settings");
    if (!plugin_->settings
             .emplace(typeid(T),
                      [](const harmos::SettingValues &values) {
                        return std::make_shared<const T>(values);
                      })
             .second)
      throw std::invalid_argument("Declare Settings: List Each Class Once");
    const T defaults;
    native_.add([declarations = defaults.declarations()](harmos::plugin::Registrar &registrar) {
      for (const auto &declaration : declarations)
        registrar.add(declaration);
    });
  }
  template <class Q, class R> void operation(const operations::OperationValue<Q, R> &operation) {
    Registrar registrar(native_);
    registrar.add(operation.native(plugin_));
  }
  template <class T> void record(templates::Record<T> record) {
    const auto identity = templates::build_identifier(record.name, record.identifier, identifier());
    if (!plugin_->records.emplace(record.key, identity).second)
      throw std::invalid_argument("Declare Plugin Records: List Each Record Once");
    auto *contract = records_.add_records();
    contract->mutable_metadata()->set_identifier(identity);
    contract->mutable_metadata()->set_label(record.label.empty() ? identity : record.label);
    contract->set_message(decltype(templates::detail::payload_message<T>())::descriptor()->full_name());
    native_.add([](harmos::plugin::Registrar &registrar) {
      registrar.add(harmos::plugin::Descriptor<decltype(templates::detail::payload_message<T>())>{});
    });
  }
  friend class Plugins;
  friend class Client;
  friend class RegisteredPlugin;
  friend class Cases;
  Plugin &context_operations();
  Metadata metadata_;
  std::string version_;
  std::shared_ptr<detail::PluginState> plugin_;
  std::unordered_map<std::type_index, std::vector<std::pair<std::string, std::string>>> bindings_;
  template <class Q>
  static templates::Context execution_context(harmos::plugin::Context &transport, const Q &request, const std::string &template_id,
                                              const std::shared_ptr<templates::detail::Executions> &executions,
                                              std::shared_ptr<const templates::detail::Bindings> bindings, const std::string &action,
                                              std::string item, std::shared_ptr<detail::PluginState> plugin);
  harmos::plugin::Plugin compose() const;
  harmos::plugin::Plugin native_;
  dokime::Suites suites_;
  PromptDefinitions prompts_;
  RecordContracts records_;
  SecretsDeclarations secrets_;
  TraceabilityHandler traceability_;
  std::shared_ptr<templates::detail::Executions> executions_;
};
template <class T> PluginRecord::PluginRecord(templates::Record<T> record) {
  apply = [record = std::move(record)](Plugin &plugin) {
    plugin.record(record);
  };
}
template <class Q, class R> PluginOperation::PluginOperation(operations::OperationValue<Q, R> operation) {
  apply = [operation = std::move(operation)](Plugin &plugin) {
    plugin.operation(operation);
  };
}
template <class T> PluginSettings PluginSettings::of() {
  PluginSettings value;
  value.apply = [](Plugin &plugin) {
    plugin.settings<T>();
  };
  return value;
}
template <class T> PluginResource PluginResource::of() {
  PluginResource value;
  value.apply = [](Plugin &plugin) {
    plugin.resource<T>();
  };
  return value;
}
} // namespace dokime
