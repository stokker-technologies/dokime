/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "dokime/plugin.hpp"
#include "dokime/plugin/v1/criteria.pb.h"
#include "dokime/plugin/v1/executions.pb.h"
#include "dokime/plugin/v1/steps.pb.h"
#include "dokime/plugin/v1/test_cases.pb.h"
#include "dokime/plugin/v1/traceability.pb.h"
#include "inputs.hpp"
#include <cctype>
#include <google/protobuf/empty.pb.h>
#include <google/protobuf/util/message_differencer.h>
#include <limits>
#include <regex>
#include <set>
#include <sstream>

using dokime::plugin::v1::CriteriaEvaluateRequest;
using dokime::plugin::v1::CriteriaEvaluateResponse;
using dokime::plugin::v1::ExecutionsCleanupRequest;
using dokime::plugin::v1::ExecutionsCleanupResponse;
using dokime::plugin::v1::ExecutionsInitializeRequest;
using dokime::plugin::v1::ExecutionsInitializeResponse;
using dokime::plugin::v1::StepsExecuteRequest;
using dokime::plugin::v1::StepsExecuteResponse;
using dokime::plugin::v1::TestCasesMaterializeRequest;
using dokime::plugin::v1::TestCasesMaterializeResponse;
using dokime::plugin::v1::TraceabilityReadRequest;
using dokime::plugin::v1::TraceabilityReadResponse;
using google::protobuf::Empty;
using std::all_of;
using std::find_if;
using std::function;
using std::isalpha;
using std::istringstream;
using std::isupper;
using std::optional;
using std::regex;
using std::regex_replace;
using std::replace;
using std::size_t;
using std::to_string;
using std::tolower;
using std::toupper;
using std::transform;
using std::unordered_map;
using std::vector;
using std::chrono::duration_cast;
using std::chrono::nanoseconds;

using google::protobuf::util::MessageDifferencer;
using harmos::Declarations;
using harmos::OperationError;
using harmos::VISIBILITY_PROTECTED;
using harmos::plugin::Contribution;
using harmos::plugin::Operation;

using std::invalid_argument;
using std::lock_guard;
using std::make_shared;
using std::move;
using std::runtime_error;
using std::set;
using std::shared_ptr;
using std::string;
using std::uint32_t;
using std::chrono::seconds;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

namespace dokime::detail {
google::protobuf::Timestamp timestamp(std::chrono::sys_time<nanoseconds> value) {
  const auto elapsed = duration_cast<nanoseconds>(value.time_since_epoch()).count();
  auto whole = elapsed / 1000000000;
  auto fraction = elapsed % 1000000000;
  if (fraction < 0) {
    --whole;
    fraction += 1000000000;
  }
  google::protobuf::Timestamp result;
  result.set_seconds(whole);
  result.set_nanos(static_cast<int>(fraction));
  return result;
}
std::chrono::sys_time<nanoseconds> instant(const google::protobuf::Timestamp &value) {
  return std::chrono::sys_time<nanoseconds>(seconds(value.seconds()) + nanoseconds(value.nanos()));
}
Scalar decode_scalar(const Value &value) {
  if (value.has_file())
    return Scalar{File(value.file())};
  if (value.has_null())
    return {};
  if (value.has_boolean())
    return Scalar{value.boolean()};
  if (value.has_integer())
    return Scalar{value.integer()};
  if (value.has_unsigned_integer())
    return Scalar{value.unsigned_integer()};
  if (value.has_number())
    return Scalar{value.number()};
  if (value.has_text())
    return Scalar{value.text()};
  if (value.has_data())
    return Scalar{vector<std::uint8_t>(value.data().begin(), value.data().end())};
  if (value.has_exact())
    return Scalar{Scalar::Exact{value.exact().numerator(), value.exact().denominator(), value.exact().negative()}};
  if (value.has_datetime())
    return Scalar{instant(value.datetime())};
  if (value.has_list()) {
    vector<Scalar> values;
    for (const auto &item : value.list().values())
      values.push_back(decode_scalar(item));
    return Scalar{move(values)};
  }
  throw runtime_error("Decode Scalar: Read a Supported Host Value");
}

Value encode_scalar(const Scalar &value) {
  Value result;
  std::visit(
      [&](const auto &item) {
        if constexpr (std::is_same_v<std::decay_t<decltype(item)>, std::monostate>)
          result.mutable_null();
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, File>)
          *result.mutable_file() = item.value();
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, bool>)
          result.set_boolean(item);
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, std::int64_t>)
          result.set_integer(item);
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, std::uint64_t>)
          result.set_unsigned_integer(item);
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, double>)
          result.set_number(item);
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, string>)
          result.set_text(item);
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, vector<std::uint8_t>>)
          result.set_data(string(item.begin(), item.end()));
        else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, Scalar::Exact>) {
          result.mutable_exact()->set_numerator(item.numerator);
          result.mutable_exact()->set_denominator(item.denominator);
          result.mutable_exact()->set_negative(item.negative);
        } else if constexpr (std::is_same_v<std::decay_t<decltype(item)>, std::chrono::sys_time<nanoseconds>>) {
          *result.mutable_datetime() = timestamp(item);
        } else {
          auto *list = result.mutable_list();
          for (const auto &element : item)
            *list->add_values() = encode_scalar(element);
        }
      },
      value.value);
  return result;
}

void StoredNames::qualify(google::protobuf::Message &message) const {
  const auto rename = [](const auto &names, const string &local) {
    const auto found = names.find(local);
    return found == names.end() ? local : found->second;
  };
  if (auto *expression = dynamic_cast<payloads::DataExpression *>(&message)) {
    if (expression->has_stream())
      expression->mutable_stream()->set_identifier(rename(streams, expression->stream().identifier()));
    if (expression->has_record())
      expression->mutable_record()->set_identifier(rename(records, expression->record().identifier()));
  } else if (auto *transform = dynamic_cast<payloads::TransformExpression *>(&message)) {
    if (transform->has_at())
      transform->mutable_at()->set_record_type(rename(records, transform->at().record_type()));
    if (transform->has_time_between())
      transform->set_time_between(rename(records, transform->time_between()));
  } else if (auto *plot = dynamic_cast<payloads::Plot *>(&message)) {
    for (auto &marker : *plot->mutable_marker_records())
      marker = rename(records, marker);
  }
  const auto *reflection = message.GetReflection();
  vector<const google::protobuf::FieldDescriptor *> fields;
  reflection->ListFields(message, &fields);
  for (const auto *field : fields) {
    if (field->cpp_type() != google::protobuf::FieldDescriptor::CPPTYPE_MESSAGE)
      continue;
    if (!field->is_repeated())
      qualify(*reflection->MutableMessage(&message, field));
    else
      for (int index = 0; index < reflection->FieldSize(message, field); ++index)
        qualify(*reflection->MutableRepeatedMessage(&message, field, index));
  }
}
} // namespace dokime::detail
namespace dokime::templates {
SampleWindow detail::window(const harmos::plugin::Window &value) {
  return {dokime::detail::instant(value.start), seconds(value.period.seconds()) + nanoseconds(value.period.nanos()), value.count};
}
invalid_argument detail::miscounted(const string &stream, std::uint64_t due, size_t returned) {
  return invalid_argument("Observe " + stream + ": Return " + to_string(due) + " Rows, One per Sample, Not " + to_string(returned));
}

Metadata metadata(string identifier, string label) {
  Metadata value;
  value.set_identifier(move(identifier));
  value.set_label(move(label));
  return value;
}
string build_identifier(string name, optional<string> explicit_identifier, string prefix, bool class_name) {
  string local;
  if (explicit_identifier) {
    local = *explicit_identifier;
  } else {
    if (class_name) {
      for (const auto &suffix : {string("TestTemplate"), string("Plugin"), string("Suite")})
        if (name.ends_with(suffix)) {
          name.resize(name.size() - suffix.size());
          break;
        }
    }
    name = regex_replace(name, regex("([A-Z]+)([A-Z][a-z])"), "$1_$2");
    name = regex_replace(name, regex("([a-z0-9])([A-Z])"), "$1_$2");
    for (const auto character : name)
      local += character >= 'A' && character <= 'Z' ? static_cast<char>(character + ('a' - 'A')) : character;
  }
  if (local.empty() || local.find_first_not_of(" \t\r\n") == string::npos)
    throw invalid_argument("Build Plugin: Supply a Nonempty Declaration Identifier");
  return prefix.empty() ? local : prefix + "." + local;
}
string build_label(string name) {
  for (const auto &suffix : {string("TestTemplate"), string("Plugin"), string("Suite")}) {
    if (!name.ends_with(suffix))
      continue;
    name.resize(name.size() - suffix.size());
    break;
  }
  name = regex_replace(name, regex("([A-Z]+)([A-Z][a-z])"), "$1 $2");
  name = regex_replace(name, regex("([a-z0-9])([A-Z])"), "$1 $2");
  replace(name.begin(), name.end(), '_', ' ');
  istringstream input(name);
  vector<string> words;
  for (string word; input >> word;)
    words.push_back(move(word));
  const set<string> minor{"a", "an", "the", "and", "but", "or", "nor", "as", "at", "by", "for", "in", "of", "on", "per", "to", "via"};
  string result;
  for (size_t index = 0; index < words.size(); ++index) {
    auto word = words[index];
    const bool uppercase = all_of(word.begin(), word.end(), [](unsigned char value) {
      return !isalpha(value) || isupper(value);
    });
    if (!uppercase) {
      transform(word.begin(), word.end(), word.begin(), [](unsigned char value) {
        return static_cast<char>(tolower(value));
      });
      if (index == 0 || index + 1 == words.size() || !minor.contains(word))
        word[0] = static_cast<char>(toupper(static_cast<unsigned char>(word[0])));
    }
    if (!result.empty())
      result += ' ';
    result += word;
  }
  return result;
}
PromptDeclaration::PromptDeclaration(string name, string text, vector<string> choices, optional<string> identifier)
    : Declaration(move(name), text, move(identifier)) {
  value.set_message(text);
  value.set_archetype(PROMPT_ARCHETYPE_CHOICE);
  value.mutable_metadata()->set_label(text);
  if (choices.empty())
    choices.push_back("OK");
  set<string> labels;
  size_t index = 0;
  for (const auto &choice : choices) {
    if (!labels.insert(choice).second)
      throw invalid_argument("Declare Prompt: Supply Distinct Action Labels");
    auto *action = value.add_actions();
    action->set_identifier(to_string(index++));
    action->set_label(choice);
  }
}
PromptDeclaration::PromptDeclaration(string name, Prompt value, optional<string> identifier)
    : Declaration(move(name), value.metadata().label(), identifier), value(move(value)) {
  if (!identifier && !this->value.metadata().identifier().empty())
    this->identifier = this->value.metadata().identifier();
}
} // namespace dokime::templates

namespace dokime {
namespace {
// Apply an Author's Declared Policy and Replay Safety; the Host Validates Both When the Plugin Registers.
template <class Q, class R>
void declare(Operation<Q, R> &operation, const optional<operations::OperationPolicy> &policy, bool replay_safe) {
  if (replay_safe)
    operation.replay_safe();
  if (policy)
    operation.policy(operations::detail::encode_policy(*policy));
}
// A Case as the Host Freezes It, With the Declaration Behind Each Member by Identifier.
struct BoundCase {
  TestCase message;
  unordered_map<string, templates::Step> steps;
  unordered_map<string, templates::Criterion> criteria;
};
// The Identifiers These Streams Are Stored Under, Once Each.
vector<string> stored(const detail::PluginState &plugin, const vector<templates::StreamSource> &sources) {
  vector<string> result;
  for (const auto &source : sources) {
    auto identity = source.stream.identifier;
    if (source.stream.shape) {
      const auto found = plugin.names.streams.find(identity);
      if (found == plugin.names.streams.end())
        throw invalid_argument("Materialize Stream " + source.stream.label + ": List It on the Template First");
      identity = found->second;
    }
    if (find(result.begin(), result.end(), identity) == result.end())
      result.push_back(move(identity));
  }
  return result;
}
// The Members a Template Declares, Each Under the Operation It Registers, and What Picks a Case's From Them.
struct Procedure {
  shared_ptr<const templates::detail::Bindings> bindings;
  shared_ptr<detail::PluginState> plugin;
  vector<templates::Step> steps;
  vector<templates::Criterion> criteria;
  vector<string> streams;
  function<templates::Case(const TestCase &)> materialize;

  template <class Parameters> BoundCase bind(const Parameters &parameters) const {
    BoundCase bound;
    *bound.message.mutable_parameters() = parameters;
    auto chosen = materialize ? materialize(bound.message) : templates::Case{};
    for (const auto &stream : chosen.streams ? stored(*plugin, *chosen.streams) : streams) {
      if (find(streams.begin(), streams.end(), stream) == streams.end())
        throw invalid_argument("Materialize Stream " + stream + ": List It on the Template First");
      bound.message.add_streams(stream);
    }
    for (auto &step : select("Step", chosen.steps, steps, bound.steps)) {
      auto *value = bound.message.add_steps();
      *value->mutable_metadata() = templates::metadata(move(step.identity), move(step.label));
      value->set_operation(bindings->identifiers.at(step.declared->key));
      value->set_repeatable(step.declared->repeatable);
    }
    for (auto &criterion : select("Criterion", chosen.criteria, criteria, bound.criteria)) {
      auto *value = bound.message.add_criteria();
      *value->mutable_metadata() = templates::metadata(move(criterion.identity), move(criterion.label));
      value->set_operation(bindings->identifiers.at(criterion.declared->key));
    }
    return bound;
  }
  // Builds a Frozen Case Again to Run It, Refusing One the Template No Longer Builds.
  BoundCase rebind(const TestCase &frozen) const {
    auto bound = bind(frozen.parameters());
    if (!MessageDifferencer::Equals(bound.message, frozen))
      throw invalid_argument("Run " + bindings->template_id +
                             ": Create the Case Again; Its materialize No Longer Builds the Same Case From These Parameters");
    return bound;
  }

private:
  template <class Member> struct Selected {
    string identity;
    string label;
    const Member *declared;
  };
  template <class Member>
  vector<Selected<Member>> select(const string &kind, const optional<vector<Member>> &chosen, const vector<Member> &declared,
                                  unordered_map<string, Member> &bound) const {
    vector<Selected<Member>> selected;
    for (const auto &item : chosen ? *chosen : declared) {
      const auto action = "Materialize " + kind + " " + item.label;
      const auto source = find_if(declared.begin(), declared.end(), [&](const Member &value) {
        return value.key == item.key;
      });
      if (source == declared.end())
        throw invalid_argument(action + ": Pass a Method the Template Declares as a " + kind);
      if (!item.complete)
        throw invalid_argument(action + ": Pass the Arguments Its Method Takes, as in .arguments = {2}");
      if (!runs_as(item, *source))
        throw invalid_argument(action + ": State How It Runs on the Template's " + kind + ", Not on the Case's");
      const auto identity = item.identifier ? templates::build_identifier(item.name, item.identifier, bindings->template_id)
                                            : bindings->identifiers.at(item.key);
      if (!bound.emplace(identity, item).second)
        throw invalid_argument(action + ": Give It an identifier No Other " + kind + " of the Case Has, Not " + identity);
      selected.push_back({identity, item.label, &*source});
    }
    return selected;
  }
  template <class Member> static bool runs_as(const Member &item, const Member &declared) {
    if constexpr (requires { item.repeatable; })
      if (item.repeatable && !declared.repeatable)
        return false;
    const auto encode = [](const optional<operations::OperationPolicy> &policy) {
      return policy ? operations::detail::encode_policy(*policy) : harmos::OperationPolicy{};
    };
    return (!item.replay_safe || declared.replay_safe) &&
           (!item.policy || MessageDifferencer::Equals(encode(item.policy), encode(declared.policy)));
  }
};
} // namespace
using templates::build_identifier;
using templates::Declaration;
using templates::HostOperation;
using templates::metadata;
using templates::Template;
namespace payloads = detail::payloads;

template <class Q>
templates::Context Plugin::execution_context(harmos::plugin::Context &transport, const Q &request, const string &template_id,
                                             const shared_ptr<templates::detail::Executions> &executions,
                                             shared_ptr<const templates::detail::Bindings> bindings, const string &action, string item,
                                             shared_ptr<dokime::detail::PluginState> plugin) {
  const auto &origin = request.origin();
  const bool same_case = MessageDifferencer::Equals(request.test_case(), origin.plugin_run().test_case());
  const bool has_entry = !origin.plugin_run().plugin().empty();
  const bool same_template = origin.plugin_run().template_() == template_id;
  if (request.execution().empty() || transport.scope() != request.execution() || !origin.has_plugin_run() || !same_case || !same_template ||
      !has_entry)
    throw invalid_argument(action + ": Supply Matching Execution Scope, Template and Frozen Origin");
  auto resources = executions->open(request.execution());
  {
    lock_guard lock(resources->mutex);
    resources->test_case = request.test_case();
  }
  return templates::Context(transport, request.test_case(), move(item), move(resources), move(bindings), move(plugin));
}
Plugin::Plugin(string identifier, string version, PluginContents contents)
    : metadata_(metadata(identifier, contents.label ? move(*contents.label) : templates::build_label(identifier))), version_(version),
      plugin_(make_shared<dokime::detail::PluginState>()), native_(move(identifier), move(version)),
      traceability_(move(contents.traceability)), executions_(make_shared<templates::detail::Executions>()) {
  if (metadata_.label().find_first_not_of(" \t\r\n\f\v") == string::npos)
    throw invalid_argument("Declare Plugin " + metadata_.identifier() + ": Give It a Label");
  metadata_.set_description(move(contents.description));
  for (auto &tag : contents.tags)
    metadata_.add_tags(move(tag));
  for (const auto &[name, value] : contents.attributes)
    (*metadata_.mutable_attributes())[name] = detail::encode_scalar(value);
  plugin_->plugin = this;
  context_operations();
  for (const auto &lane : contents.lanes)
    native_.lane(lane);
  if (contents.failure)
    native_.failure_mapper(move(contents.failure));
  for (const auto &resource : contents.resources)
    resource.apply(*this);
  for (const auto &settings : contents.settings)
    settings.apply(*this);
  for (auto &secret : contents.secrets) {
    if (!plugin_->secrets.insert(secret.identifier).second)
      throw invalid_argument("Declare Secret " + secret.label + ": State Another Identifier; " + secret.identifier + " Is Already Used");
    auto *declared = secrets_.add_secrets();
    *declared->mutable_metadata() = metadata(build_identifier({}, move(secret.identifier)), move(secret.label));
    declared->set_required(secret.required);
  }
  // Every Name Is Known Before a Document or Another Template Reads It.
  for (const auto &suite : contents.suites)
    for (const auto &value : suite.templates)
      capture(value.members);
  for (const auto &suite : contents.suites)
    for (const auto &value : suite.templates)
      for (const auto &source : value.members.streams)
        if (source.stream.shape && !fed_.contains(member(source.stream.identifier)))
          write(source.stream);
  for (auto &suite : contents.suites)
    this->suite(move(suite));
  for (const auto &operation : contents.operations)
    operation.apply(*this);
}
void Plugin::capture(const templates::TemplateOptions &members) {
  Registrar registrar(native_);
  for (const auto &observer : members.observers) {
    const auto &stream = observer.stream_;
    const auto known = plugin_->names.streams.find(stream.identifier);
    if (known == plugin_->names.streams.end() || fed_.at(known->second) != observer.type_)
      observer.register_(registrar, feed(stream, observer.type_), plugin_);
    for (const auto &record : observer.records_)
      store(record);
  }
  for (const auto &record : members.records)
    store(record);
}

string Plugin::feed(const templates::AnyStream &stream, std::type_index observer) {
  if (stream.label.find_first_not_of(" \t\r\n") == string::npos)
    throw invalid_argument("Declare Stream " + stream.identifier + ": Give It a Label");
  const auto identity = member(stream.identifier);
  if (!fed_.emplace(identity, observer).second)
    throw invalid_argument("Declare Observer of " + stream.identifier + ": Feed Each Stream From One Observer");
  plugin_->names.streams.emplace(stream.identifier, identity);
  auto *contract = streams_.add_streams();
  contract->set_identifier(identity);
  stream.shape->contracts(*contract->mutable_fields());
  return identity;
}

void Plugin::write(const templates::AnyStream &stream) {
  const auto identity = member(stream.identifier);
  const auto &row = *stream.shape->row;
  for (const auto &known : streams_.streams()) {
    if (known.identifier() != identity)
      continue;
    if (known.row() != row.full_name())
      throw invalid_argument("Declare Stream " + identity + ": Share One Row Struct Across Templates");
    return;
  }
  if (stream.label.find_first_not_of(" \t\r\n") == string::npos)
    throw invalid_argument("Declare Stream " + stream.identifier + ": Give It a Label");
  for (int index = 0; index < row.field_count(); ++index)
    if (row.field(index)->is_repeated())
      throw invalid_argument("Declare Stream " + stream.identifier + ": Give " + string(row.field(index)->name()) +
                             " One Value per Row, Not a List");
  plugin_->names.streams.emplace(stream.identifier, identity);
  auto *contract = streams_.add_streams();
  contract->set_identifier(identity);
  contract->set_label(stream.label);
  contract->set_row(string(row.full_name()));
  stream.shape->contracts(*contract->mutable_fields());
  stream.shape->declare(native_);
}

void Plugin::store(const templates::AnyRecord &record) {
  const auto identity = member(record.identifier);
  plugin_->names.records.emplace(record.identifier, identity);
  if (const auto [known, inserted] = stored_.emplace(identity, record); !inserted) {
    if (known->second.shape != record.shape || known->second.label != record.label)
      throw invalid_argument("Declare Record \"" + record.label + "\" (" + record.shape->name + "): \"" + known->second.label + "\" (" +
                             known->second.shape->name + ") Already Uses " + identity + "; State Another Identifier");
    return;
  }
  auto *contract = records_.add_records();
  *contract->mutable_metadata() = metadata(identity, record.label);
  contract->set_message(record.shape->row->full_name());
  record.shape->contracts(*contract->mutable_fields());
  record.shape->declare(native_);
}

// An Identifier Already Under the Plugin Stays as Written.
string Plugin::member(const string &local) const {
  return local.starts_with(identifier() + ".") ? local : build_identifier({}, local, identifier());
}

void Plugin::suite(Suite suite) {
  const auto suite_id = build_identifier(suite.name, suite.identifier, {}, true);
  for (const auto &existing : suites_.suites())
    if (existing.metadata().identifier() == suite_id)
      throw invalid_argument("Build Plugin: Supply Unique Suite Identifiers");

  // Validate Every Declaration Before Registering Operations.
  set<string> templates;
  vector<shared_ptr<templates::detail::Bindings>> bound;
  for (const auto &value : suite.templates) {
    const auto id = build_identifier(value.name, value.identifier, suite_id, true);
    if (!templates.insert(id).second)
      throw invalid_argument("Build Plugin: Supply Unique Template Identifiers");
    for (const auto &existing : suites_.suites())
      for (const auto &previous : existing.templates())
        if (previous.metadata().identifier() == id)
          throw invalid_argument("Build Plugin: Supply Unique Template Identifiers");
    auto bindings = make_shared<templates::detail::Bindings>();
    bindings->template_id = id;
    set<string> names;
    for (const auto &name : {"materialize", "initialize", "cleanup"})
      names.insert(build_identifier(name, {}, id));
    auto bind = [&](const Declaration &member, const string &owner) {
      const auto identity = build_identifier(member.name, member.identifier, owner);
      if (!names.insert(identity).second || !bindings->identifiers.emplace(member.key, identity).second)
        throw invalid_argument("Build Plugin: Give Every Template Member a Unique Declaration and Identifier: " + identity);
    };
    for (const auto &step : value.members.steps) {
      bind(step, id);
      if (!step.run)
        throw invalid_argument("Declare Step: Supply a Handler");
    }
    for (const auto &criterion : value.members.criteria) {
      bind(criterion, id);
      if (!criterion.evaluate)
        throw invalid_argument("Declare Criterion: Supply a Handler");
    }
    for (const auto &prompt : value.members.prompts)
      bind(prompt, id);
    if (value.type != typeid(void))
      bindings_[value.type].emplace_back(suite_id, id);
    bound.push_back(move(bindings));
  }
  Registrar registrar(native_);
  payloads::Suite declaration;
  *declaration.mutable_metadata() = metadata(suite_id, suite.label.empty() ? templates::build_label(suite.name) : suite.label);
  size_t index = 0;
  for (auto &value : suite.templates) {
    const auto bindings = bound[index++];
    const auto id = bindings->template_id;
    payloads::TestCaseTemplate definition;
    *definition.mutable_metadata() = metadata(id, value.label.empty() ? templates::build_label(value.name) : value.label);
    definition.mutable_parameters()->Assign(value.parameters.begin(), value.parameters.end());
    for (auto &prompt : value.members.prompts) {
      const auto identity = bindings->identifiers.at(prompt.key);
      prompt.value.mutable_metadata()->set_identifier(identity);
      prompt.value.set_owner_suite(suite_id);
      prompt.value.set_template_(id);
      bindings->prompts.emplace(prompt.key, prompt.value);
      *prompts_.add_prompts() = move(prompt.value);
    }
    const auto state = executions_;
    const auto plugin = plugin_;
    vector<templates::StreamSource> captured;
    for (const auto &observer : value.members.observers)
      captured.emplace_back(observer.stream_);
    captured.insert(captured.end(), value.members.streams.begin(), value.members.streams.end());
    const auto procedure = make_shared<const Procedure>(Procedure{bindings, plugin, move(value.members.steps), move(value.members.criteria),
                                                                  stored(*plugin, captured), move(value.materialize)});
    for (const auto &step : procedure->steps) {
      const auto operation_id = bindings->identifiers.at(step.key);
      // Declare the Procedure on the Template So Catalogs Show It Before Materialization.
      auto *declared = definition.add_steps();
      *declared->mutable_metadata() = metadata(operation_id, step.label);
      declared->set_operation(operation_id);
      declared->set_repeatable(step.repeatable);
      Operation<StepsExecuteRequest, StepsExecuteResponse> operation(
          operation_id, VISIBILITY_PROTECTED,
          [state, plugin, procedure, id, item = operation_id](harmos::plugin::Context &transport, StepsExecuteRequest request) {
            bool matches = false;
            for (const auto &step : request.test_case().steps())
              matches = matches || (step.metadata().identifier() == request.step() && step.operation() == item);
            if (!matches)
              throw invalid_argument("Execute Step: Supply the Item Bound to This Operation");
            auto ctx = execution_context(transport, request, id, state, procedure->bindings, "Execute Step", request.step(), plugin);
            procedure->rebind(request.test_case()).steps.at(request.step()).run(ctx);
            return StepsExecuteResponse{};
          });
      declare(operation, step.policy, step.replay_safe);
      registrar.add(operation);
    }
    for (const auto &criterion : procedure->criteria) {
      const auto operation_id = bindings->identifiers.at(criterion.key);
      Operation<CriteriaEvaluateRequest, CriteriaEvaluateResponse> evaluation(
          operation_id, VISIBILITY_PROTECTED,
          [state, plugin, procedure, id, item = operation_id](harmos::plugin::Context &transport, CriteriaEvaluateRequest request) {
            bool matches = false;
            for (const auto &criterion : request.test_case().criteria())
              matches = matches || (criterion.metadata().identifier() == request.criterion() && criterion.operation() == item);
            if (!matches)
              throw invalid_argument("Evaluate Criterion: Supply the Item Bound to This Operation");
            auto ctx =
                execution_context(transport, request, id, state, procedure->bindings, "Evaluate Criterion", request.criterion(), plugin);
            const auto answer = procedure->rebind(request.test_case()).criteria.at(request.criterion()).evaluate(ctx);
            CriteriaEvaluateResponse response;
            if (const auto *passed = std::get_if<bool>(&answer.value)) {
              response.set_passed(*passed);
              return response;
            }
            auto *checks = response.mutable_checks();
            for (const auto &check : std::get<vector<templates::Check>>(answer.value)) {
              auto *judged = checks->add_checks();
              judged->set_label(check.label);
              *judged->mutable_value() = detail::encode_scalar(check.value.scalar);
              if (check.min)
                *judged->mutable_min() = detail::encode_scalar(check.min->scalar);
              if (check.max)
                *judged->mutable_max() = detail::encode_scalar(check.max->scalar);
              if (check.equals)
                *judged->mutable_equals() = detail::encode_scalar(check.equals->scalar);
              judged->set_unit(check.unit);
            }
            return response;
          });
      declare(evaluation, criterion.policy, criterion.replay_safe);
      registrar.add(evaluation);
    }
    const auto bind_document = [&](const optional<documents::Document> &document,
                                   payloads::Document &(*target)(payloads::TestCaseTemplate &)) {
      if (!document)
        return;
      auto message = documents::detail::document(*document);
      plugin->names.qualify(message);
      target(definition) = move(message);
    };
    bind_document(value.members.execution_document, [](payloads::TestCaseTemplate &target) -> payloads::Document & {
      return *target.mutable_execution_document();
    });
    bind_document(value.members.cycle_document, [](payloads::TestCaseTemplate &target) -> payloads::Document & {
      return *target.mutable_cycle_document();
    });
    definition.set_materialize(build_identifier("materialize", {}, id));
    registrar.add(Operation<TestCasesMaterializeRequest, TestCasesMaterializeResponse>(
        build_identifier("materialize", {}, id), VISIBILITY_PROTECTED,
        [id, procedure](harmos::plugin::Context &transport, TestCasesMaterializeRequest request) {
          try {
            transport.scope();
            throw invalid_argument("Materialize Test Case: Omit the Execution Scope");
          } catch (const OperationError &failure) {
            if (failure.value.code() != "scope_required")
              throw;
          }
          if (request.template_() != id)
            throw invalid_argument("Materialize Test Case: Supply the Bound Template Without an Execution Scope");
          TestCasesMaterializeResponse response;
          *response.mutable_test_case() = procedure->bind(request.parameters()).message;
          return response;
        }));
    if (value.initialize || std::any_of(value.parameters.begin(), value.parameters.end(), [](const payloads::Parameter &item) {
          return item.type() == VALUE_TYPE_FILE;
        })) {
      definition.set_initialize(build_identifier("initialize", {}, id));
      registrar.add(Operation<ExecutionsInitializeRequest, ExecutionsInitializeResponse>(
          build_identifier("initialize", {}, id), VISIBILITY_PROTECTED,
          [state, plugin, procedure, bindings, id, initialize = move(value.initialize)](harmos::plugin::Context &transport,
                                                                                        ExecutionsInitializeRequest request) {
            auto ctx = execution_context(transport, request, id, state, bindings, "Initialize Execution", {}, plugin);
            procedure->rebind(request.test_case());
            if (initialize)
              initialize(ctx);
            return ExecutionsInitializeResponse{};
          }));
    }
    // Always Register Cleanup So the Host Can Release Execution Resources.
    definition.set_cleanup(build_identifier("cleanup", {}, id));
    registrar.add(Operation<ExecutionsCleanupRequest, ExecutionsCleanupResponse>(
        build_identifier("cleanup", {}, id), VISIBILITY_PROTECTED,
        [state, plugin, bindings, id, cleanup = move(value.cleanup)](harmos::plugin::Context &transport, ExecutionsCleanupRequest request) {
          try {
            auto ctx = execution_context(transport, request, id, state, bindings, "Clean Up Execution", {}, plugin);
            ctx.termination_ = request.termination();
            if (cleanup)
              cleanup(ctx);
          } catch (...) {
            state->close(request.execution());
            throw;
          }
          state->close(request.execution());
          return ExecutionsCleanupResponse{};
        }));
    *declaration.add_templates() = move(definition);
  }
  *suites_.add_suites() = move(declaration);
}
Plugin &Plugin::context_operations() {
  Registrar registrar(native_);
  registrar.add(HostOperation::BackendEnvironment);
  registrar.add(HostOperation::ContentArtifactsCreate);
  registrar.add(HostOperation::FilesUploadsCreate);
  registrar.add(HostOperation::FilesRead);
  registrar.add(HostOperation::FilesUploadsAppend);
  registrar.add(HostOperation::FilesUploadsPublish);
  registrar.add(HostOperation::FilesUploadsDelete);
  registrar.add(HostOperation::FilesCapturesCopy);
  registrar.add(HostOperation::FilesCapturesStream);
  registrar.add(HostOperation::FilesCapturesMirror);
  registrar.add(HostOperation::FilesCapturesStop);
  registrar.add(HostOperation::FilesFollowsOpen);
  registrar.add(HostOperation::FilesFollowsRead);
  registrar.add(HostOperation::FilesFollowsClose);
  registrar.add(HostOperation::PromptsCreate);
  registrar.add(HostOperation::PluginsSettingsList);
  registrar.add(HostOperation::SecretsGet);
  registrar.add(HostOperation::EvidenceRecordsAppend);
  registrar.add(HostOperation::EvidenceRecordsList);
  registrar.add(HostOperation::EvidenceSamplesAppend);
  registrar.add(HostOperation::EvidenceSamplesCount);
  registrar.add(HostOperation::EvidenceStatistics);
  registrar.add(HostOperation::ExecutionsProgressGet);
  registrar.add(HostOperation::ExecutionsProgressSet);
  registrar.add(HostOperation::EvidenceLogsAppend);
  registrar.add(HostOperation::EvidenceTraceabilityGet);
  registrar.add(HostOperation::EvidenceTraceabilitySet);
  registrar.add(HostOperation::DocumentsAppendParts);
  registrar.add(HostOperation::TimeGet);
  registrar.add(HostOperation::TimeSleep);
  return *this;
}
harmos::plugin::Plugin Plugin::compose() const {
  auto result = native_;
  Registrar registrar(result);
  registrar.add(Operation<Empty, Empty>(identifier() + ".initialize", VISIBILITY_PROTECTED,
                                        [plugin = plugin_](harmos::plugin::Context &transport, const Empty &) {
                                          operations::Context context(transport, plugin);
                                          try {
                                            plugin->activate(context);
                                            context.plugin().initialize(context);
                                          } catch (...) {
                                            plugin->close();
                                            throw;
                                          }
                                          return Empty{};
                                        }));
  registrar.add(Operation<Empty, Empty>(identifier() + ".finalize", VISIBILITY_PROTECTED,
                                        [plugin = plugin_, executions = executions_](harmos::plugin::Context &transport, const Empty &) {
                                          operations::Context context(transport, plugin);
                                          try {
                                            context.plugin().finalize(context);
                                          } catch (...) {
                                            executions->clear();
                                            plugin->close();
                                            throw;
                                          }
                                          executions->clear();
                                          plugin->close();
                                          return Empty{};
                                        }));
  registrar.add(Contribution{metadata_});
  if (traceability_) {
    TraceabilityContribution contribution;
    contribution.set_read(identifier() + ".traceability.read");
    registrar.add(Operation<TraceabilityReadRequest, TraceabilityReadResponse>(
        contribution.read(), VISIBILITY_PROTECTED,
        [plugin = plugin_, read = traceability_](harmos::plugin::Context &transport, const TraceabilityReadRequest &) {
          operations::Context context(transport, plugin);
          TraceabilityReadResponse response;
          for (auto &entry : read(context)) {
            auto *value = response.add_entries();
            *value->mutable_metadata() = metadata(move(entry.identifier), move(entry.label));
            *value->mutable_value() = move(entry.value);
            value->set_unit(move(entry.unit));
            value->set_section(move(entry.section));
          }
          return response;
        }));
    registrar.add(Contribution{contribution});
  }
  if (suites_.suites_size()) {
    auto suites = suites_;
    detail::register_inputs(registrar, identifier(), suites);
    registrar.add(Contribution{suites});
  }
  if (prompts_.prompts_size())
    registrar.add(Contribution{prompts_});
  if (records_.records_size())
    registrar.add(Contribution{records_});
  if (streams_.streams_size())
    registrar.add(Contribution{streams_});
  if (secrets_.secrets_size())
    registrar.add(Contribution{secrets_});
  return result;
}
Declarations Plugin::declarations() const {
  return compose().declarations();
}
PluginDescription Plugin::describe() const {
  PluginDescription description;
  description.identifier = identifier();
  description.label = metadata_.label();
  description.version = version_;
  for (const auto &suite : suites_.suites()) {
    SuiteDescription described;
    described.identifier = suite.metadata().identifier();
    described.label = suite.metadata().label();
    for (const auto &value : suite.templates()) {
      TemplateDescription item;
      item.identifier = value.metadata().identifier();
      item.label = value.metadata().label();
      for (const auto &step : value.steps())
        item.steps.push_back({step.metadata().identifier(), step.metadata().label()});
      described.templates.push_back(move(item));
    }
    description.suites.push_back(move(described));
  }
  for (const auto &record : records_.records())
    description.records.push_back({{record.metadata().identifier(), record.metadata().label()}, record.message()});
  description.prompts.assign(prompts_.prompts().begin(), prompts_.prompts().end());
  const auto catalog = declarations();
  description.lanes.assign(catalog.lanes().begin(), catalog.lanes().end());
  for (const auto &operation : catalog.operations())
    description.operations.push_back({operation.id(), operation.request(), operation.response(),
                                      static_cast<operations::Visibility>(operation.visibility()), operation.lane()});
  return description;
}
Plugin::Plugin(Plugin &&other) noexcept
    : metadata_(move(other.metadata_)), version_(move(other.version_)), plugin_(move(other.plugin_)), bindings_(move(other.bindings_)),
      native_(move(other.native_)), suites_(move(other.suites_)), prompts_(move(other.prompts_)), records_(move(other.records_)),
      streams_(move(other.streams_)), secrets_(move(other.secrets_)), fed_(move(other.fed_)), stored_(move(other.stored_)),
      traceability_(move(other.traceability_)), executions_(move(other.executions_)) {
  plugin_->plugin = this;
}
} // namespace dokime

/* === Private Functions === */

/* === Entry Point === */
