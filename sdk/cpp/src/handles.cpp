/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

// Standard Library Imports
#include <algorithm>
#include <set>
#include <stop_token>

// Third Party Imports
#include <grpc/event_engine/event_engine.h>
#include <openssl/evp.h>

// Local Imports
#include "dokime/client.hpp"
#include "dokime/detail/client.hpp"
#include "dokime/detail/transfers.hpp"

using grpc_event_engine::experimental::ShutdownDefaultEventEngine;
using harmos::OperationError;
using ::harmos::host::v1::PLUGIN_STATE_CONNECTING;
using ::harmos::host::v1::PLUGIN_STATE_OFFLINE;
using ::harmos::host::v1::PLUGIN_STATE_READY;
using ::harmos::host::v1::PLUGIN_STATE_STOPPED;
using ::harmos::host::v1::PLUGIN_STATE_STOPPING;
using ::harmos::host::v1::PLUGIN_STATE_UNAVAILABLE;
using ::harmos::host::v1::PluginPlacement;
using ::harmos::host::v1::PluginValue;
using harmos::model::Failure;
using std::invalid_argument;
using std::lock_guard;
using std::make_shared;
using std::move;
using std::optional;
using std::runtime_error;
using std::shared_ptr;
using std::string;
using std::uint64_t;
using std::uint8_t;
using std::vector;
using std::chrono::nanoseconds;
using std::chrono::seconds;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

namespace dokime::detail {
string invoke_public(const shared_ptr<ClientState> &client, const string &identifier, const string &fingerprint, const string &payload) {
  client::OperationsGetOptions lookup;
  lookup.context = client->context();
  const auto operation = client->transport->operations.get(identifier, lookup);
  if (operation.contract().fingerprint() != fingerprint || operation.contract().visibility() != harmos::VISIBILITY_PUBLIC)
    throw invalid_argument("Invoke Operation: Select a Public Operation Matching the Declared Contract");
  client::InvocationsCreateOptions options;
  options.context = client->context();
  return client->transport->invocations.create(identifier, fingerprint, payload, options);
}
vector<std::uint8_t> archive(const shared_ptr<ClientState> &client, const client::EvidenceSubject &subject) {
  client::EvidenceArchiveOptions options;
  options.context = client->context();
  const auto result = client->transport->evidence.archive(subject, options);
  if (!result.has_file())
    throw runtime_error("Download Evidence: Seal the Subject and Read Its Retained Archive");
  return download(client, result.file());
}
Note create_note(const shared_ptr<ClientState> &client, const string &cycle, const string &execution, const string &text,
                 optional<string> request_id) {
  AnnotationOwner owner;
  if (execution.empty())
    owner.mutable_owner()->set_cycle_id(cycle);
  else {
    owner.mutable_owner()->mutable_execution()->set_cycle_id(cycle);
    owner.mutable_owner()->mutable_execution()->set_execution_id(execution);
  }
  NoteWritable writable;
  writable.set_message(text);
  client::EvidenceNotesCreateOptions options;
  options.request_id = mutation_identity(move(request_id));
  options.context = client->context();
  const auto result = client->transport->evidence.notes.create(owner, writable, options);
  const auto &value = result.note();
  Note note{value.note_id(), value.message(), {}, instant(value.created_at()), value.scope().cycle_id(), {}};
  if (value.has_author())
    note.author = value.author();
  if (!value.scope().execution_id().empty())
    note.execution = value.scope().execution_id();
  return note;
}
shared_ptr<grpc::ClientContext> ClientState::context() const {
  lock_guard lock(contexts_mutex);
  if (closed) {
    Failure failure;
    failure.set_classification(harmos::CLASSIFICATION_CANCELLED);
    failure.set_code("client_closed");
    failure.set_message("The Client Is Closed");
    failure.set_action("Connect a New Client");
    throw OperationError(move(failure));
  }
  auto context = make_shared<grpc::ClientContext>();
  if (!access_key.empty())
    context->AddMetadata("authorization", "Bearer " + access_key);
  std::erase_if(contexts, [](const auto &context) {
    return context.expired();
  });
  contexts.push_back(context);
  return context;
}
UploadOperations uploads(const shared_ptr<ClientState> &client) {
  return {[client](const harmos::FileMetadata &metadata, const string &identity) {
            client::FilesUploadsCreateOptions options;
            options.request_id = identity;
            options.context = client->context();
            return client->transport->files.uploads.create(metadata, options);
          },
          [client](const harmos::Upload &upload, uint64_t offset, const string &data, const string &identity) {
            client::FilesUploadsAppendOptions options;
            options.request_id = identity;
            options.context = client->context();
            return client->transport->files.uploads.append(upload, offset, data, options);
          },
          [client](const harmos::Upload &upload, uint64_t length, const string &digest, const string &identity) {
            client::FilesUploadsPublishOptions options;
            options.request_id = identity;
            options.context = client->context();
            return client->transport->files.uploads.publish(upload, length, digest, options);
          },
          [client](const harmos::Upload &upload, const string &identity) {
            client::FilesUploadsDeleteOptions options;
            options.request_id = identity;
            options.context = client->context();
            client->transport->files.uploads.delete_(upload, options);
          }};
}
vector<uint8_t> download(const shared_ptr<ClientState> &client, const harmos::FileReference &file) {
  client::FilesGetOptions options;
  options.context = client->context();
  const auto limits = client->transport->files.get(file, options);
  if (!limits.chunk_bytes() || file.sha256().size() != 32)
    throw runtime_error("Download Evidence: Read Valid Transfer Bounds and a SHA-256 Digest");
  vector<uint8_t> data;
  while (data.size() < file.length()) {
    client::FilesReadOptions reading;
    reading.context = client->context();
    const auto page = client->transport->files.read(file, data.size(), limits.chunk_bytes(), reading);
    if (page.total_length() != file.length() || page.sha256() != file.sha256() || page.data().empty() ||
        page.data().size() > limits.chunk_bytes() || page.data().size() > file.length() - data.size())
      throw runtime_error("Download Evidence: Read the Retained File Identity and Requested Range");
    data.insert(data.end(), page.data().begin(), page.data().end());
  }
  if (harmos::plugin::detail::sha256(string(data.begin(), data.end())) != file.sha256())
    throw runtime_error("Download Evidence: Obtain Content Matching the Retained SHA-256 Digest");
  return data;
}
Artifact publish_artifact(const shared_ptr<ClientState> &client, const ArtifactScope &scope, const string &name,
                          const ArtifactContent &content, const ArtifactOptions &options, optional<string> request_id) {
  const auto identity = mutation_identity(move(request_id));
  harmos::FileMetadata metadata;
  metadata.set_scope(scope.execution_id().empty() ? "cycle/" + scope.cycle_id() : "execution/" + scope.execution_id());
  metadata.set_media_type(options.mime);
  const auto file = upload(uploads(client), content, metadata, identity);
  client::ContentArtifactsCreateOptions attach;
  attach.scope = scope;
  attach.request_id = identity + "/attach";
  attach.caption = options.caption;
  attach.context = client->context();
  const auto result = client->transport->content.artifacts.create(file, name, options.mime, attach);
  return artifact_value(result.artifact());
}
shared_ptr<ExecutionState> ExecutionState::bind(shared_ptr<ClientState> client, client::ExecutionDetail detail,
                                                shared_ptr<CycleState> cycle, shared_ptr<CaseState> test_case) {
  const auto &summary = detail.summary();
  if (summary.execution_id().empty() || detail.cycle_id().empty() || summary.case_id().empty())
    throw runtime_error("Bind Execution: Read a Complete Host Execution Binding");
  if ((cycle && cycle->summary.cycle_id() != detail.cycle_id()) || (test_case && test_case->identifier != summary.case_id()))
    throw runtime_error("Bind Execution: Read an Execution From the Requested Cycle and Case");
  if (!cycle) {
    cycle = make_shared<CycleState>();
    cycle->client = client;
    cycle->summary.set_cycle_id(detail.cycle_id());
  }
  if (!test_case) {
    test_case = make_shared<CaseState>();
    test_case->client = client;
    test_case->identifier = summary.case_id();
    test_case->suite = detail.admitted_suite().identifier();
    test_case->template_id = detail.admitted_template().identifier();
    test_case->cycle = detail.cycle_id();
  }
  return make_shared<ExecutionState>(ExecutionState{move(client), move(detail), move(cycle), move(test_case)});
}
void ExecutionState::start(string request_id) {
  client::ExecutionsStartOptions options;
  options.request_id = move(request_id);
  options.context = client->context();
  observe(
      client->transport->executions.start(detail.summary().execution_id(), client::EXECUTION_MODE_AUTOMATIC, client->operator_name, options)
          .execution());
}
void ExecutionState::observe(client::ExecutionDetail observed) {
  if (observed.summary().execution_id() != detail.summary().execution_id() || observed.cycle_id() != cycle->summary.cycle_id() ||
      observed.summary().case_id() != test_case->identifier)
    throw runtime_error("Observe Execution: Read the Original Execution, Cycle and Case Identities");
  detail = move(observed);
}
} // namespace dokime::detail

namespace dokime {
Client::Client(shared_ptr<detail::ClientState> state) : state_(move(state)) {}
Client::Client(Client &&) noexcept = default;
Client &Client::operator=(Client &&other) noexcept {
  if (this != &other) {
    try {
      close();
    } catch (...) {
    }
    state_ = move(other.state_);
  }
  return *this;
}
Client::~Client() {
  try {
    close();
  } catch (...) {
  }
}
void Client::close() {
  if (!state_)
    return;
  lock_guard registration_lock(state_->registrations_mutex);
  if (state_->closed)
    return;
  std::exception_ptr cleanup_failure;
  const auto registrations = state_->registrations;
  for (const auto &[identifier, registration] : registrations) {
    try {
      if (registration->listener) {
        registration->listener->close();
        registration->listener.reset();
      }
    } catch (...) {
      if (!cleanup_failure)
        cleanup_failure = std::current_exception();
      if (registration->listener) {
        try {
          registration->listener->close();
        } catch (...) {
          // Preserve the First Cleanup Failure While Closing Every Owned Listener.
        }
        registration->listener.reset();
      }
    }
    try {
      if (registration->plugin)
        registration->plugin->plugin_->close();
    } catch (...) {
      if (!cleanup_failure)
        cleanup_failure = std::current_exception();
    }
    registration->plugin.reset();
  }
  state_->closed = true;
  state_->prompt_worker.request_stop();
  {
    lock_guard lock(state_->contexts_mutex);
    for (const auto &context : state_->contexts)
      if (const auto active = context.lock())
        active->TryCancel();
    state_->contexts.clear();
  }
  if (state_->prompt_worker.joinable())
    state_->prompt_worker.join();
  {
    lock_guard lock(state_->prompt_mutex);
    state_->prompt_handler = {};
  }
  state_->bindings.clear();
  state_->registrations.clear();
  state_->transport.reset();
  state_->channel.reset();
  if (cleanup_failure)
    std::rethrow_exception(cleanup_failure);
  if (state_->prompt_failure)
    std::rethrow_exception(state_->prompt_failure);
}
namespace detail {
using PromptHandler = std::function<PromptAnswer(const PromptQuestion &)>;
/// Reads a watch's next frame and opens it again when the host ended it at its time limit; a reopened one replays the current state.
template <class Frame, class Open> static std::optional<Frame> next_frame(std::optional<harmos::ClientStream<Frame>> &watch, Open open) {
  while (true) {
    if (!watch)
      watch.emplace(open());
    try {
      return watch->next();
    } catch (const OperationError &error) {
      if (error.value.classification() != harmos::CLASSIFICATION_TIMED_OUT)
        throw;
      watch.reset();
    }
  }
}
/// Replies to the pending prompts of one execution, or of all without one, until the watch ends or `stop` cancels it; a question `select`
/// gives no handler for stays pending.
static void answer_prompts(const std::shared_ptr<ClientState> &state, const optional<string> &execution, const std::stop_token &stop,
                           const std::function<PromptHandler(const PromptQuestion &)> &select) {
  optional<std::stop_callback<std::function<void()>>> cancel;
  const auto open = [&] {
    client::PromptsWatchOptions options;
    options.execution_id = execution;
    options.context = state->context();
    cancel.emplace(stop, [context = options.context] {
      context->TryCancel();
    });
    return state->transport->prompts.watch("", true, options);
  };
  optional<harmos::ClientStream<client::PromptsWatchResponse>> watch;
  std::set<string> answered;
  while (const auto frame = next_frame(watch, open)) {
    if (frame->has_resync_required())
      throw OperationError(frame->resync_required());
    for (const auto &view : frame->prompts()) {
      const auto &prompt = view.prompt();
      if (view.has_response() || answered.contains(prompt.prompt_id()))
        continue;
      const auto &asked = prompt.definition();
      PromptQuestion question{.identifier = prompt.prompt_id(),
                              .label = asked.metadata().label(),
                              .text = asked.message(),
                              .choices = {asked.choices().begin(), asked.choices().end()},
                              .fields = {},
                              .execution = prompt.scope().execution_id()};
      const auto handler = select(question);
      if (!handler)
        continue;
      for (const auto &item : asked.fields()) {
        PromptField field{.name = item.metadata().identifier(),
                          .label = item.metadata().label(),
                          .unit = item.unit(),
                          .value = {},
                          .choices = {},
                          .required = item.required()};
        if (item.expression().has_literal())
          field.value = decode_scalar(item.expression().literal());
        for (const auto &choice : item.choices())
          field.choices.push_back(decode_scalar(choice));
        question.fields.push_back(move(field));
      }
      const auto answer = handler(question);
      MapValue values;
      for (const auto &[name, value] : answer.values)
        (*values.mutable_values())[name] = encode_scalar(value);
      client::PromptsAnswersCreateOptions responding;
      responding.request_id = mutation_identity({});
      responding.context = state->context();
      state->transport->prompts.answers.create(prompt.prompt_id(), answer.choice, values, !answer.cancelled, responding);
      answered.insert(prompt.prompt_id());
    }
  }
}
} // namespace detail
void Client::on_prompt(std::function<PromptAnswer(const PromptQuestion &)> handler) {
  const auto state = state_;
  state->context();
  {
    lock_guard lock(state->prompt_mutex);
    state->prompt_handler = move(handler);
    if (state->prompt_worker.joinable() || !state->prompt_handler)
      return;
  }
  state->prompt_worker = std::jthread([state](std::stop_token stop) {
    try {
      detail::answer_prompts(state, {}, stop, [&state](const PromptQuestion &question) {
        lock_guard lock(state->prompt_mutex);
        return state->running.contains(question.execution) ? detail::PromptHandler{} : state->prompt_handler;
      });
    } catch (const OperationError &error) {
      if (!stop.stop_requested() || error.value.classification() != harmos::CLASSIFICATION_CANCELLED)
        state->prompt_failure = std::current_exception();
    } catch (...) {
      state->prompt_failure = std::current_exception();
    }
  });
}
Execution Client::run_one(const std::vector<Case> &cases, Answers answers) {
  if (cases.size() != 1)
    throw std::invalid_argument("Run Template: This Selection Makes " + std::to_string(cases.size()) +
                                " Cases; Use run_all, Which Returns Every Execution");
  return run_cases(cases, move(answers)).front();
}
std::vector<Execution> Client::run_cases(const std::vector<Case> &cases, Answers answers) {
  const auto state = state_;
  // Without Answers, a Handler Given to on_prompt Keeps Replying; Without One Either, a Prompt Stops the Run.
  bool prepared = !answers.named.empty() || answers.otherwise;
  if (!prepared) {
    lock_guard lock(state->prompt_mutex);
    prepared = !state->prompt_handler;
  }
  std::set<string> unasked;
  for (const auto &[name, answer] : answers.named)
    unasked.insert(name);
  const auto answer = [&answers, &unasked](const PromptQuestion &question) {
    for (const auto &name : {question.text, question.label})
      if (const auto found = answers.named.find(name); found != answers.named.end()) {
        unasked.erase(name);
        return found->second;
      }
    if (answers.otherwise)
      return answers.otherwise(question);
    throw std::invalid_argument("Answer Prompt " + (question.text.empty() ? question.label : question.text) +
                                ": The Run Asked This Without a Prepared Answer; Add It to answers Under That Name");
  };
  auto cycle = this->cycle(cases.empty() ? "" : cases.front().label());
  std::vector<Execution> executions;
  for (const auto &test_case : cases) {
    auto execution = cycle.execution(test_case);
    std::exception_ptr unanswered;
    std::jthread asking;
    if (prepared) {
      {
        lock_guard lock(state->prompt_mutex);
        state->running.insert(execution.identifier());
      }
      asking = std::jthread([&](std::stop_token stop) {
        try {
          detail::answer_prompts(state, execution.identifier(), stop, [&answer](const PromptQuestion &) {
            return answer;
          });
          throw runtime_error("Answer Prompts: Run Again; the Host Ended the Watch of Its Prompts");
        } catch (...) {
          if (stop.stop_requested())
            return;
          unanswered = std::current_exception();
          // Nobody Can Answer Any More: End the Run Before Saying Why.
          try {
            execution.stop();
          } catch (const OperationError &) {
          }
        }
      });
    }
    std::exception_ptr failure;
    try {
      auto progress = execution.run();
      while (progress.next())
        ;
      execution.seal();
    } catch (...) {
      failure = std::current_exception();
    }
    if (prepared) {
      asking.request_stop();
      asking.join();
      lock_guard lock(state->prompt_mutex);
      state->running.erase(execution.identifier());
    }
    if (unanswered)
      std::rethrow_exception(unanswered);
    if (failure)
      std::rethrow_exception(failure);
    executions.push_back(move(execution));
  }
  cycle.seal();
  if (!unasked.empty()) {
    string names;
    for (const auto &name : unasked)
      names += (names.empty() ? "" : ", ") + name;
    throw std::invalid_argument("Answer Prompts: No Prompt Asked " + names + "; Name Each Answer After Its Prompt's Text or Label");
  }
  return executions;
}
Plugins Client::plugins() const {
  return Plugins(state_);
}
Cases Client::cases() const {
  return Cases(state_);
}
Cycles Client::cycles() const {
  return Cycles(state_);
}
Executions Client::executions() const {
  return Executions(state_);
}
Cycle Client::cycle(const string &label, optional<string> request_id) {
  Metadata metadata;
  metadata.set_label(label);
  client::CyclesCreateOptions options;
  options.request_id = detail::mutation_identity(move(request_id));
  options.context = state_->context();
  const auto result = state_->transport->cycles.create({}, metadata, false, "", state_->operator_name, options);
  if (!result.has_cycle() || result.cycle().cycle_id().empty())
    throw runtime_error("Create Cycle: Read the Host-Assigned Cycle Identity");
  return Cycle(make_shared<detail::CycleState>(detail::CycleState{state_, result.cycle(), {}}));
}
Cases::Cases(shared_ptr<detail::ClientState> client) : client_(move(client)) {}
Case Cases::get(const string &identifier, const string &cycle) {
  client::CasesGetOptions options;
  options.context = client_->context();
  const auto result = client_->transport->cases.get(identifier, cycle, options);
  const auto &summary = result.value().summary();
  if (summary.case_id() != identifier)
    throw runtime_error("Read Case: Read the Requested Case Identity");
  return Case(make_shared<detail::CaseState>(detail::CaseState{client_, summary.case_id(), summary.metadata().label(), summary.suite_id(),
                                                               summary.template_id(), cycle, result.resolved_at()}));
}
vector<Case> Cases::create_type(std::type_index type, const vector<Values> &cases, CaseOptions options) {
  vector<detail::TemplateBinding> matches;
  if (const auto found = client_->bindings.find(type); found != client_->bindings.end())
    for (const auto &binding : found->second)
      if ((!options.plugin || *options.plugin == binding.plugin) && (!options.suite || *options.suite == binding.suite))
        matches.push_back(binding);
  if (matches.size() != 1)
    throw invalid_argument("Create Cases: Register One Unambiguous Plugin and Suite for This Template");
  const auto &binding = matches.front();
  return send(binding.template_id, binding.plugin, binding.suite, cases, move(options.request_id));
}

vector<Case> Cases::create(const string &template_id, const string &plugin, const string &suite,
                           const vector<std::map<string, Scalar>> &cases, optional<string> request_id) {
  vector<Values> stated;
  for (const auto &value : cases) {
    auto &item = stated.emplace_back();
    for (const auto &[name, scalar] : value)
      item.emplace_back(name, detail::encode_scalar(scalar));
  }
  return send(template_id, plugin, suite, stated, move(request_id));
}

vector<Case> Cases::send(const string &template_id, const string &plugin, const string &suite, const vector<Values> &cases,
                         optional<string> request_id) {
  if (template_id.empty() || plugin.empty() || suite.empty())
    throw invalid_argument("Create Cases: Supply Explicit Plugin, Suite and Template Identities");
  if (cases.empty())
    throw invalid_argument("Create Cases: Pass at Least One Parameters Value, or None for the Template's Defaults");
  client::SelectionPlan plan;
  for (const auto &stated : cases) {
    auto *selection = plan.add_selections();
    selection->set_suite_id(suite);
    selection->set_template_id(template_id);
    for (const auto &[name, value] : stated) {
      auto *parameter = selection->add_parameters();
      parameter->set_key(name);
      *parameter->mutable_value()->add_values() = value;
    }
  }
  client::CasesCreateOptions options;
  options.request_id = detail::mutation_identity(move(request_id));
  options.context = client_->context();
  const auto result = client_->transport->cases.create(plan, false, options);
  vector<Case> created;
  for (const auto &value : result.cases())
    created.push_back(Case(make_shared<detail::CaseState>(
        detail::CaseState{client_, value.case_id(), value.metadata().label(), value.suite_id(), value.template_id(), {}, {}})));
  return created;
}

string Execution::stored(const EvidenceName &name) const {
  const auto prefix = state_->detail.origin().plugin_run().plugin() + ".";
  if (!name.declared || name.identifier.starts_with(prefix))
    return name.identifier;
  if (prefix == ".")
    throw invalid_argument("Read Evidence: State the Stored Identifier of " + name.identifier + "; No Plugin Ran This Execution");
  return prefix + name.identifier;
}
string Execution::frozen_step(const string &step) const {
  const auto &run = state_->detail.origin().plugin_run();
  return detail::frozen_step(run.test_case(), run.template_(), step);
}
Case::Case(shared_ptr<detail::CaseState> state) : state_(move(state)) {}
const string &Case::identifier() const {
  return state_->identifier;
}
const string &Case::label() const {
  return state_->label;
}
const string &Case::suite() const {
  return state_->suite;
}
const string &Case::template_id() const {
  return state_->template_id;
}
Case &Case::refresh() {
  client::CasesGetOptions options;
  options.context = state_->client->context();
  const auto result = state_->client->transport->cases.get(identifier(), state_->cycle, options);
  const auto &summary = result.value().summary();
  if (summary.case_id() != identifier())
    throw runtime_error("Refresh Case: Read the Original Case Identity");
  state_->label = summary.metadata().label();
  state_->suite = summary.suite_id();
  state_->template_id = summary.template_id();
  state_->at = result.resolved_at();
  return *this;
}
std::map<string, Scalar> Case::parameters() {
  if (!state_->at)
    refresh();
  client::CasesParametersOptions options;
  options.at = state_->at;
  options.context = state_->client->context();
  const auto result = state_->client->transport->cases.parameters(identifier(), state_->cycle, options);
  std::map<string, Scalar> values;
  for (const auto &value : result.parameters())
    values.emplace(value.name(), detail::decode_scalar(value.value()));
  return values;
}
Cycles::Cycles(shared_ptr<detail::ClientState> client) : client_(move(client)) {}
Cycle Cycles::get(const string &identifier) {
  client::CyclesGetOptions options;
  options.context = client_->context();
  const auto result = client_->transport->cycles.get(identifier, options);
  if (result.cycle().cycle_id() != identifier)
    throw runtime_error("Read Cycle: Read the Requested Cycle Identity");
  return Cycle(make_shared<detail::CycleState>(detail::CycleState{client_, result.cycle(), result.revision()}));
}
vector<Cycle> Cycles::list(const string &text, int page_size) {
  if (page_size < 0)
    throw invalid_argument("List Cycles: Supply a Nonnegative Page Size");
  client::CyclesListOptions options;
  options.page.emplace().set_page_size(page_size);
  client::CycleFilter filter;
  filter.set_text(text);
  vector<Cycle> cycles;
  std::set<string> tokens;
  while (true) {
    options.context = client_->context();
    const auto page = client_->transport->cycles.list({}, filter, {}, options);
    if (options.at && options.at->SerializeAsString() != page.resolved_at().SerializeAsString())
      throw runtime_error("List Cycles: Retain the Original Read Cut");
    options.at = page.resolved_at();
    for (const auto &summary : page.cycles())
      cycles.push_back(Cycle(make_shared<detail::CycleState>(detail::CycleState{client_, summary, {}})));
    if (page.next_page_token().empty())
      return cycles;
    if (!tokens.insert(page.next_page_token()).second)
      throw runtime_error("List Cycles: Continue With a New Page Token");
    options.page->set_page_token(page.next_page_token());
  }
}
Cycle::Cycle(shared_ptr<detail::CycleState> state) : state_(move(state)) {}
vector<std::uint8_t> Cycle::evidence() {
  client::EvidenceSubject subject;
  subject.set_cycle(identifier());
  return detail::archive(state_->client, subject);
}
Note Cycle::note(const string &text, optional<string> request_id) {
  return detail::create_note(state_->client, identifier(), "", text, move(request_id));
}
Artifact Cycle::artifact(const string &name, const ArtifactContent &content, const ArtifactOptions &options, optional<string> request_id) {
  ArtifactScope scope;
  scope.set_cycle_id(identifier());
  return detail::publish_artifact(state_->client, scope, name, content, options, move(request_id));
}
const string &Cycle::identifier() const {
  return state_->summary.cycle_id();
}
const string &Cycle::label() const {
  return state_->summary.metadata().label();
}
bool Cycle::sealed() const {
  return state_->summary.sealed();
}
Cycle &Cycle::refresh() {
  client::CyclesGetOptions options;
  options.context = state_->client->context();
  const auto result = state_->client->transport->cycles.get(identifier(), options);
  if (result.cycle().cycle_id() != identifier())
    throw runtime_error("Refresh Cycle: Read the Original Cycle Identity");
  state_->summary = result.cycle();
  state_->revision = result.revision();
  return *this;
}
Execution Cycle::execution(const Case &test_case, optional<string> request_id) {
  if (test_case.state_->client != state_->client)
    throw invalid_argument("Create Execution: Select a Case From This Client");
  const auto identity = detail::mutation_identity(move(request_id));
  client::ExecutionBinding binding;
  binding.set_case_id(test_case.identifier());
  // Match Python's UUIDv5 Under the URL Namespace.
  const unsigned char url_namespace[] = {0x6b, 0xa7, 0xb8, 0x11, 0x9d, 0xad, 0x11, 0xd1, 0x80, 0xb4, 0x00, 0xc0, 0x4f, 0xd4, 0x30, 0xc8};
  const string prefix(reinterpret_cast<const char *>(url_namespace), sizeof(url_namespace));
  const auto name = prefix + "dokime/execution/" + identifier() + "/" + identity;
  unsigned char bytes[EVP_MAX_MD_SIZE];
  unsigned int length = 0;
  if (EVP_Digest(name.data(), name.size(), bytes, &length, EVP_sha1(), nullptr) != 1 || length != 20)
    throw runtime_error("Create Execution Identity: Initialize the UUIDv5 Digest");
  static constexpr char digits[] = "0123456789abcdef";
  string execution_id;
  for (int index = 0; index < 16; ++index) {
    if (index == 4 || index == 6 || index == 8 || index == 10)
      execution_id += '-';
    auto byte = static_cast<unsigned char>(bytes[index]);
    if (index == 6)
      byte = (byte & 15) | 80;
    if (index == 8)
      byte = (byte & 63) | 128;
    execution_id += digits[byte >> 4];
    execution_id += digits[byte & 15];
  }
  binding.set_execution_id(execution_id);
  client::ExecutionsCreateOptions options;
  options.request_id = identity;
  options.context = state_->client->context();
  const auto result = state_->client->transport->executions.create(identifier(), {binding}, state_->client->operator_name, options);
  if (result.executions_size() != 1)
    throw runtime_error("Create Execution: Read Exactly One Bound Execution");
  return Execution(detail::ExecutionState::bind(state_->client, result.executions(0), state_, test_case.state_));
}
void Cycle::seal(optional<string> request_id) {
  client::CyclesSealOptions options;
  options.request_id = detail::mutation_identity(move(request_id));
  options.context = state_->client->context();
  const auto result = state_->client->transport->cycles.seal(identifier(), options);
  if (!result.cycle().sealed())
    throw runtime_error("Seal Cycle: Read the Sealed Cycle");
  state_->summary = result.cycle();
}
Executions::Executions(shared_ptr<detail::ClientState> client) : client_(move(client)) {}
Execution Executions::get(const string &identifier) {
  client::ExecutionsGetOptions options;
  options.context = client_->context();
  const auto result = client_->transport->executions.get(identifier, options);
  if (result.execution().summary().execution_id() != identifier)
    throw runtime_error("Read Execution: Read the Requested Execution Identity");
  return Execution(detail::ExecutionState::bind(client_, result.execution()));
}
vector<Execution> Executions::list(const string &cycle, const string &template_id, const string &state, int page_size) {
  if (page_size < 0)
    throw invalid_argument("List Executions: Supply a Nonnegative Page Size");
  client::ExecutionSelection selection;
  if (!cycle.empty())
    selection.add_cycle_ids(cycle);
  if (!template_id.empty())
    selection.add_template_ids(template_id);
  if (!state.empty()) {
    if (state == "open" || state == "Open")
      selection.add_statuses(client::EXECUTION_STATE_OPEN);
    else if (state == "closed" || state == "Closed")
      selection.add_statuses(client::EXECUTION_STATE_CLOSED);
    else if (state == "sealed" || state == "Sealed")
      selection.add_statuses(client::EXECUTION_STATE_SEALED);
    else
      throw invalid_argument("List Executions: Select Open, Closed or Sealed");
  }
  client::ExecutionsListOptions options;
  options.page.emplace().set_page_size(page_size);
  vector<Execution> executions;
  std::set<string> tokens;
  while (true) {
    options.context = client_->context();
    const auto page = client_->transport->executions.list(cycle, selection, {}, {}, options);
    if (options.at && options.at->SerializeAsString() != page.resolved_at().SerializeAsString())
      throw runtime_error("List Executions: Retain the Original Read Cut");
    options.at = page.resolved_at();
    for (const auto &detail : page.executions())
      executions.push_back(Execution(detail::ExecutionState::bind(client_, detail)));
    if (page.next_page_token().empty())
      return executions;
    if (!tokens.insert(page.next_page_token()).second)
      throw runtime_error("List Executions: Continue With a New Page Token");
    options.page->set_page_token(page.next_page_token());
  }
}
Execution::Execution(shared_ptr<detail::ExecutionState> state) : state_(move(state)) {}
vector<std::uint8_t> Execution::evidence() {
  client::EvidenceSubject subject;
  subject.set_execution(identifier());
  return detail::archive(state_->client, subject);
}
Note Execution::note(const string &text, optional<string> request_id) {
  return detail::create_note(state_->client, state_->cycle->summary.cycle_id(), identifier(), text, move(request_id));
}
Artifact Execution::artifact(const string &name, const ArtifactContent &content, const ArtifactOptions &options,
                             optional<string> request_id) {
  ArtifactScope scope;
  scope.set_execution_id(identifier());
  return detail::publish_artifact(state_->client, scope, name, content, options, move(request_id));
}
const string &Execution::identifier() const {
  return state_->detail.summary().execution_id();
}
Cycle Execution::cycle() const {
  return Cycle(state_->cycle);
}
Case Execution::test_case() const {
  return Case(state_->test_case);
}
Execution &Execution::refresh() {
  client::ExecutionsGetOptions options;
  options.context = state_->client->context();
  state_->observe(state_->client->transport->executions.get(identifier(), options).execution());
  return *this;
}
void Execution::start(optional<string> request_id) {
  state_->start(detail::mutation_identity(move(request_id)));
}
void Execution::stop(optional<string> request_id) {
  client::ExecutionsStopOptions options;
  options.request_id = detail::mutation_identity(move(request_id));
  options.context = state_->client->context();
  state_->observe(state_->client->transport->executions.stop(identifier(), options).execution());
}
static Outcome read_outcome(const client::ExecutionOutcome &value) {
  const auto known = [](auto status) {
    if (status < 0 || status > static_cast<int>(ResultStatus::Blocked))
      throw runtime_error("Read Outcome: Read a Known Result Status");
    return static_cast<ResultStatus>(status);
  };
  if (value.has_not_evaluated())
    return {ResultStatus::Pending, "not_evaluated", value.not_evaluated().reason(), value.not_evaluated().termination(), {}};
  if (value.has_evaluated())
    return {known(static_cast<int>(value.evaluated().status())), "evaluated", value.evaluated().reason(), {}, {}};
  if (value.has_declared())
    return {known(static_cast<int>(value.declared().status())), "declared", value.declared().reason(), {}, value.declared().importer()};
  throw runtime_error("Read Outcome: Seal the Execution First");
}
Outcome Execution::outcome() {
  refresh();
  return read_outcome(state_->detail.summary().outcome());
}
Outcome Execution::seal(optional<string> request_id) {
  client::ExecutionsSealOptions options;
  options.request_id = detail::mutation_identity(move(request_id));
  options.context = state_->client->context();
  return read_outcome(state_->client->transport->executions.seal(identifier(), options).outcome());
}
ProgressStream Execution::watch() {
  auto state = std::make_unique<detail::ProgressState>();
  state->execution = state_;
  return ProgressStream(move(state));
}
ProgressStream Execution::run(optional<string> request_id) {
  auto state = std::make_unique<detail::ProgressState>();
  state->execution = state_;
  state->start = detail::mutation_identity(move(request_id));
  return ProgressStream(move(state));
}
ProgressStream::ProgressStream(std::unique_ptr<detail::ProgressState> state) : state_(move(state)) {}
ProgressStream::ProgressStream(ProgressStream &&) noexcept = default;
ProgressStream &ProgressStream::operator=(ProgressStream &&) noexcept = default;
ProgressStream::~ProgressStream() = default;
void ProgressStream::close() {
  if (!state_)
    return;
  state_->watch.reset();
  state_->finished = true;
}
optional<Progress> ProgressStream::next() try {
  if (!state_ || state_->finished)
    return {};
  const auto execution = state_->execution;
  if (state_->start) {
    execution->start(move(*state_->start));
    state_->start.reset();
  }
  const auto frame = detail::next_frame(state_->watch, [&execution] {
    client::ExecutionsProgressWatchOptions options;
    options.context = execution->client->context();
    return execution->client->transport->executions.progress.watch(execution->detail.summary().execution_id(), options);
  });
  if (!frame) {
    close();
    throw runtime_error("Watch Execution: Reconnect to Observe the Required Sealed State");
  }
  Progress progress{frame->phase(), frame->value().completed(), frame->value().total(), frame->value().label(), frame->sealed()};
  if (progress.sealed)
    close();
  return progress;
} catch (...) {
  close();
  throw;
}
Plugins::Plugins(shared_ptr<detail::ClientState> client) : client_(move(client)) {}
RegisteredPlugin Plugins::register_owned(shared_ptr<Plugin> plugin, optional<string> address) {
  lock_guard lock(client_->registrations_mutex);
  client_->context();
  const auto identifier = plugin->identifier();
  if (client_->registrations.contains(identifier))
    throw invalid_argument("Register Plugin: Unregister This Client's Existing Plugin First");
  const auto selected = address.value_or("127.0.0.1:0");
  auto registration = make_shared<detail::RegistrationState>();
  registration->client = client_;
  registration->plugin = move(plugin);
  registration->listener.emplace(registration->plugin->compose().start(selected));
  const auto endpoint = "http://" + registration->listener->address();
  try {
    PluginPlacement placement;
    placement.mutable_remote()->set_url(endpoint);
    PluginValue value;
    value.set_enabled(true);
    client::PluginsCreateOptions options;
    options.context = client_->context();
    options.sdk_version = DOKIME_SDK_VERSION;
    registration->entry = client_->transport->plugins.create(identifier, placement, value, options);
    if (registration->entry.name() != identifier)
      throw runtime_error("Register Plugin: Read the Requested Plugin Entry Identity");
    client_->registrations.emplace(identifier, registration);
    RegisteredPlugin registered(registration);
    auto ready = [&] {
      if (registration->entry.has_failure())
        throw OperationError(registration->entry.failure());
      const auto state = registration->entry.state();
      if (state != PLUGIN_STATE_READY && state != PLUGIN_STATE_CONNECTING)
        throw runtime_error("Register Plugin: Enable the Plugin and Resolve Its Activation Failure");
      return state == PLUGIN_STATE_READY;
    };
    if (!ready()) {
      client::PluginsWatchOptions watching;
      watching.context = client_->context();
      watching.name = identifier;
      auto watch = client_->transport->plugins.watch(watching);
      while (const auto frame = watch.next()) {
        if (!frame->resync_required().empty())
          throw runtime_error("Register Plugin: Reconnect After Plugin Resynchronization");
        if (frame->has_snapshot()) {
          for (const auto &entry : frame->snapshot().entries())
            if (entry.name() == identifier)
              registration->entry = entry;
        }
        if (frame->has_change() && frame->change().entry().name() == identifier)
          registration->entry = frame->change().entry();
        if (ready())
          break;
      }
    }
    if (!ready())
      throw runtime_error("Register Plugin: Reconnect; Readiness Observation Ended Before Ready");
    for (const auto &[type, bindings] : registration->plugin->bindings_)
      for (const auto &[suite, template_id] : bindings)
        client_->bindings[type].push_back({identifier, suite, template_id});
    return registered;
  } catch (...) {
    const auto failure = std::current_exception();
    std::exception_ptr cleanup_failure;
    try {
      registration->listener->close();
    } catch (...) {
      cleanup_failure = std::current_exception();
    }
    registration->listener.reset();
    try {
      registration->plugin->plugin_->close();
    } catch (...) {
      if (!cleanup_failure)
        cleanup_failure = std::current_exception();
    }
    registration->plugin.reset();
    client_->registrations.erase(identifier);
    if (cleanup_failure)
      std::rethrow_exception(cleanup_failure);
    std::rethrow_exception(failure);
  }
}
RegisteredPlugin Plugins::get(const string &identifier) {
  lock_guard lock(client_->registrations_mutex);
  if (const auto found = client_->registrations.find(identifier); found != client_->registrations.end()) {
    RegisteredPlugin registered(found->second);
    registered.refresh();
    return registered;
  }
  client::PluginsGetOptions options;
  options.context = client_->context();
  const auto result = client_->transport->plugins.get(identifier, options);
  if (result.entry().name() != identifier)
    throw runtime_error("Read Plugin: Read the Requested Entry Identity");
  return RegisteredPlugin(make_shared<detail::RegistrationState>(detail::RegistrationState{client_, result.entry(), false, {}, {}}));
}
RegisteredPlugin::RegisteredPlugin(shared_ptr<detail::RegistrationState> state) : state_(move(state)) {}
const string &RegisteredPlugin::identifier() const {
  return state_->entry.name();
}
string RegisteredPlugin::label() const {
  return state_->entry.description().id();
}
string RegisteredPlugin::version() const {
  return state_->entry.description().version();
}
string RegisteredPlugin::state() const {
  switch (state_->entry.state()) {
  case PLUGIN_STATE_CONNECTING:
    return "Connecting";
  case PLUGIN_STATE_READY:
    return "Ready";
  case PLUGIN_STATE_STOPPING:
    return "Stopping";
  case PLUGIN_STATE_STOPPED:
    return "Stopped";
  case PLUGIN_STATE_UNAVAILABLE:
    return "Unavailable";
  case PLUGIN_STATE_OFFLINE:
    return "Offline";
  default:
    return "Unspecified";
  }
}
RegisteredPlugin &RegisteredPlugin::refresh() {
  client::PluginsGetOptions options;
  options.context = state_->client->context();
  const auto result = state_->client->transport->plugins.get(identifier(), options);
  if (result.entry().name() != identifier())
    throw runtime_error("Refresh Plugin: Read the Original Entry Identity");
  state_->entry = result.entry();
  return *this;
}
void RegisteredPlugin::unregister() {
  lock_guard lock(state_->client->registrations_mutex);
  if (state_->detached)
    return;
  try {
    refresh();
    if (state_->listener && state_->entry.placement().remote().url() != "http://" + state_->listener->address())
      throw runtime_error("Unregister Plugin: Resolve the Changed Placement Before Removing This Client's Registration");
    client::PluginsDeleteOptions options;
    options.context = state_->client->context();
    state_->client->transport->plugins.delete_(identifier(), state_->entry.revision(), options);
  } catch (const OperationError &error) {
    const auto status = error.value.details().find("grpc_status");
    if (status == error.value.details().end() || status->second != "5")
      throw;
  }
  if (state_->listener) {
    state_->listener->close();
    state_->listener.reset();
  }
  for (auto binding = state_->client->bindings.begin(); binding != state_->client->bindings.end();) {
    std::erase_if(binding->second, [&](const auto &value) {
      return value.plugin == identifier();
    });
    if (binding->second.empty())
      binding = state_->client->bindings.erase(binding);
    else
      ++binding;
  }
  state_->client->registrations.erase(identifier());
  if (state_->plugin)
    state_->plugin->plugin_->close();
  state_->plugin.reset();
  state_->detached = true;
}
void RegisteredPlugin::wait() {
  if (!state_->listener)
    throw runtime_error("Wait for Plugin: Keep Its Registered Listener Open");
  state_->listener->wait();
}
void Plugin::serve() {
  auto serve = [&] {
    if (detail::configuration::environment("HARMOS_HOST_ENDPOINT") || detail::configuration::environment("HARMOS_LAUNCH_TOKEN")) {
      compose().run();
      return;
    }
    const auto values = detail::configuration::load();
    const auto remote =
        detail::configuration::environment("DOKIME_REMOTE").value_or(values.contains("DOKIME_REMOTE") ? values.at("DOKIME_REMOTE") : "");
    if (remote.empty()) {
      compose().run("127.0.0.1:0");
      return;
    }
    ConnectionSettings settings;
    settings.remote = remote;
    auto client = connect(settings);
    // The Blocking Entry Borrows Its Author Until the Registered Listener Completes.
    auto registered = client.plugins().register_owned(shared_ptr<Plugin>(this,
                                                                         [](Plugin *) {
                                                                         }),
                                                      {});
    registered.wait();
    client.close();
  };
  try {
    serve();
  } catch (...) {
    plugin_->close();
    ShutdownDefaultEventEngine();
    throw;
  }
  plugin_->close();
  ShutdownDefaultEventEngine();
}

} // namespace dokime

/* === Private Functions === */

/* === Entry Point === */
