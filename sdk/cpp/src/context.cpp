/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "dokime/templates/context.hpp"
#include "dokime/detail/transfers.hpp"
#include "inputs.hpp"
#include <cmath>
#include <limits>

using std::invalid_argument;
using std::lock_guard;
using std::make_shared;
using std::move;
using std::optional;
using std::runtime_error;
using std::set;
using std::shared_ptr;
using std::string;
using std::unordered_map;
using std::vector;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

namespace dokime::detail {
string frozen_step(const TestCase &test_case, const string &template_id, const string &step, const string &operation) {
  const auto prefix = template_id + ".";
  string found, choices, all;
  size_t matches = 0;
  for (const auto &item : test_case.steps()) {
    const auto &identity = item.metadata().identifier();
    const auto local = identity.starts_with(prefix) ? identity.substr(prefix.size()) : identity;
    all += (all.empty() ? "" : ", ") + local;
    if (operation.empty() ? step != local && step != identity : operation != item.operation())
      continue;
    choices += (choices.empty() ? "" : ", ") + local;
    found = identity;
    ++matches;
  }
  if (matches > 1)
    throw invalid_argument("Select Step " + step + ": Several Steps Run It, So Name One by Its Identifier: " + choices);
  if (matches == 0)
    throw invalid_argument("Select Step " + step + ": Name a Step This Case Runs: " + (all.empty() ? "None" : all));
  return found;
}
} // namespace dokime::detail

namespace dokime::templates {
Artifact Context::artifact(const string &name, const ArtifactContent &content, const ArtifactOptions &options) {
  const auto identity = dokime::detail::mutation_identity({});
  auto resources = host();
  dokime::detail::UploadOperations uploads{[&](const harmos::FileMetadata &metadata, const string &id) {
                                             HostFilesUploadsCreateOptions options;
                                             options.request_id = id;
                                             return resources.files.uploads.create(metadata, options);
                                           },
                                           [&](const harmos::Upload &upload, std::uint64_t offset, const string &chunk, const string &id) {
                                             HostFilesUploadsAppendOptions options;
                                             options.request_id = id;
                                             return resources.files.uploads.append(upload, offset, chunk, options);
                                           },
                                           [&](const harmos::Upload &upload, std::uint64_t length, const string &digest, const string &id) {
                                             HostFilesUploadsPublishOptions options;
                                             options.request_id = id;
                                             return resources.files.uploads.publish(upload, length, digest, options);
                                           },
                                           [&](const harmos::Upload &upload, const string &id) {
                                             HostFilesUploadsDeleteOptions options;
                                             options.request_id = id;
                                             resources.files.uploads.delete_(upload, options);
                                           }};
  harmos::FileMetadata metadata;
  metadata.set_scope("execution/" + execution());
  metadata.set_media_type(options.mime);
  const auto file = dokime::detail::upload(uploads, content, metadata, identity);
  HostContentArtifactsCreateOptions attach;
  attach.scope.emplace().set_execution_id(execution());
  attach.request_id = identity + "/attach";
  attach.caption = options.caption;
  const auto result = resources.content.artifacts.create(file, name, options.mime, attach);
  return dokime::detail::artifact_value(result.artifact());
}
Note Context::note(const string &text) {
  // Without an Owner, the Note Belongs to the Calling Plugin's Own Execution.
  NoteWritable value;
  value.set_message(text);
  HostEvidenceNotesCreateOptions options;
  options.request_id = dokime::detail::mutation_identity({});
  return dokime::detail::note_value(host().evidence.notes.create({}, value, options).note());
}
Source::Source(harmos::Source message, const FileSelection &files, const optional<operations::Secret> &secret) : message_(move(message)) {
  message_.mutable_include()->Assign(files.include.begin(), files.include.end());
  message_.mutable_exclude()->Assign(files.exclude.begin(), files.exclude.end());
  message_.set_newest(files.newest);
  if (secret)
    message_.set_secret(secret->identifier);
}
Source Source::plugin(const string &path, const FileSelection &files) {
  harmos::Source message;
  message.set_plugin(path);
  return {move(message), files, {}};
}
Source Source::host(const string &path, const FileSelection &files) {
  harmos::Source message;
  message.set_host(path);
  return {move(message), files, {}};
}
Source Source::ftp(const string &url, const FileSelection &files, const optional<operations::Secret> &secret) {
  harmos::Source message;
  message.set_ftp(url);
  return {move(message), files, secret};
}
Source Source::ssh(const string &host, const string &path, const FileSelection &files, const optional<operations::Secret> &secret) {
  harmos::Source message;
  message.mutable_ssh()->set_host(host);
  message.mutable_ssh()->set_path(path);
  return {move(message), files, secret};
}
CaptureResult Context::copy(const Source &source, const string &output) {
  const auto reply = host().files.captures.copy(source.message(), output);
  return {{reply.artifacts().begin(), reply.artifacts().end()}, {reply.gaps().begin(), reply.gaps().end()}};
}
Capture Context::stream(const Source &source, const string &output, const CaptureOptions &options) {
  return Capture(host().files.captures.stream(source.message(), output, interval_ms(output, options)));
}
Capture Context::mirror(const Source &source, const string &output, const CaptureOptions &options) {
  return Capture(host().files.captures.mirror(source.message(), output, interval_ms(output, options)));
}
CaptureResult Capture::stop(Context &context) const {
  const auto reply = context.host().files.captures.stop(identifier_);
  return {{reply.artifacts().begin(), reply.artifacts().end()}, {reply.gaps().begin(), reply.gaps().end()}};
}
std::uint32_t Context::interval_ms(const string &output, const CaptureOptions &options) {
  auto interval = options.interval;
  if (!options.interval_setting.empty()) {
    const auto settings = host().plugins.settings.list();
    const auto &values = settings.value().values();
    const auto value = values.find(options.interval_setting);
    if (value == values.end() || !value->second.has_duration())
      throw invalid_argument("Read Setting " + options.interval_setting + ": Configure a Duration in the Plugin Settings");
    const auto &saved = value->second.duration();
    interval = std::chrono::seconds(saved.seconds()) + std::chrono::duration<double, std::nano>(saved.nanos());
  }
  const auto milliseconds = std::round(interval.count() * 1000);
  if (!(milliseconds >= 1 && milliseconds <= std::numeric_limits<std::uint32_t>::max()))
    throw invalid_argument("Start Capture " + output + ": Give an Interval From 1 ms to 49 Days");
  return static_cast<std::uint32_t>(milliseconds);
}
Environment Context::environment() {
  const auto result = host().backend.environment();
  return {result.backend_pid(), result.in_step()};
}
shared_ptr<detail::Resources> detail::Executions::open(const string &execution) {
  lock_guard lock(mutex);
  auto &resources = values[execution];
  if (!resources)
    resources = make_shared<Resources>();
  return resources;
}
void detail::Executions::close(const string &execution) {
  lock_guard lock(mutex);
  values.erase(execution);
}
void detail::Executions::clear() {
  unordered_map<string, shared_ptr<Resources>> released;
  {
    lock_guard lock(mutex);
    values.swap(released);
  }
}
Context::Context(harmos::plugin::Context &transport, TestCase test_case, string item, shared_ptr<detail::Resources> resources,
                 shared_ptr<const detail::Bindings> bindings, shared_ptr<dokime::detail::PluginState> plugin)
    : operations::Context(transport, move(plugin)), test_case_(move(test_case)), item_(move(item)), resources_(move(resources)),
      bindings_(move(bindings)) {
  if (!test_case_.parameters().empty())
    std::call_once(resources_->inputs, [&] {
      for (const auto &[key, value] : test_case_.parameters())
        if (value.has_file())
          dokime::detail::download_input(value.file(), [&](std::uint64_t offset) {
            return host().files.read(value.file().file(), offset, 0).data();
          });
    });
}

void Context::log(string text, Severity severity) {
  HostEvidenceLogsAppendOptions options;
  options.request_id = dokime::detail::mutation_identity({});
  host().evidence.logs.append(execution(), severity, text, transport_.now(), options);
}
void Context::progress(std::uint64_t completed, std::uint64_t total, string label) {
  const auto current = host().executions.progress.get();
  ExecutionProgressValue value;
  value.set_completed(completed);
  value.set_total(total);
  value.set_label(move(label));
  HostExecutionsProgressSetOptions options;
  options.request_id = dokime::detail::mutation_identity({});
  host().executions.progress.set(value, current.revision(), options);
}
void Context::traceability(string identifier, Value value, string label, string source, string unit, string section) {
  HostEvidenceTraceabilityGetOptions options;
  options.entry = identifier;
  const auto current = host().evidence.traceability.get(options);
  TraceabilityEntry entry;
  entry.mutable_metadata()->set_identifier(identifier);
  entry.mutable_metadata()->set_label(move(label));
  *entry.mutable_value() = move(value);
  entry.set_source(move(source));
  entry.set_unit(move(unit));
  entry.set_section(move(section));
  HostEvidenceTraceabilitySetOptions replacing;
  replacing.request_id = dokime::detail::mutation_identity({});
  host().evidence.traceability.set(entry, current.revision(), identifier, replacing);
}
void Context::document(const documents::Section &part, string section) {
  HostDocumentsAppendPartsOptions options;
  options.request_id = dokime::detail::mutation_identity({});
  options.subsection = documents::detail::section(part);
  plugin_->names.qualify(*options.subsection);
  host().documents.append_parts(execution(), section, move(options));
}
void Context::document(const documents::Card &part, string section) {
  HostDocumentsAppendPartsOptions options;
  options.request_id = dokime::detail::mutation_identity({});
  options.card = part.message;
  plugin_->names.qualify(*options.card);
  host().documents.append_parts(execution(), section, move(options));
}
string Context::stored_stream(const string &identifier) const {
  const auto known = plugin_->names.streams.find(identifier);
  return known == plugin_->names.streams.end() ? identifier : known->second;
}
Statistics Context::statistics_of(const documents::Expression &field, const string &step) {
  if (!field.message.has_stream())
    throw invalid_argument("Read Statistics: Pass a Stream's Field as Declared, Such as Rail::field(&Rail::voltage)");
  const auto &stream = field.message.stream();
  auto read = host().evidence.statistics(stored_stream(stream.identifier()), {}, {}, {}, stream.field(), step).statistics();
  if (read.count() == 0)
    throw runtime_error("Read Statistics: " + stream.identifier() + "." + stream.field() + " Has No Values" +
                        (step.empty() ? "" : " in Step " + step) + "; Ask samples().count() First Whether There Are Any");
  return read;
}
std::uint64_t Context::SamplesSelection::count() const {
  return context_.host().evidence.samples.count(context_.execution(), stream_, step_);
}
void Context::append_samples(const AnyStream &stream, size_t count, const SampleTimes &times,
                             const std::function<const void *(size_t)> &row) {
  constexpr size_t part_bytes = 1024 * 1024;
  const auto known = plugin_->names.streams.find(stream.identifier);
  if (known == plugin_->names.streams.end())
    throw invalid_argument("Sample Stream " + stream.label + ": List It in the Template's .streams");
  if (times.interval.count() < 0)
    throw invalid_argument("Sample Stream " + known->second + ": Give a Positive .interval Between Rows");
  const auto encode = [&](size_t first, size_t size) {
    const auto columns = stream.shape->columns();
    for (size_t index = first; index < first + size; ++index)
      stream.shape->append(*columns, row(index));
    return columns->SerializeAsString();
  };
  auto start = times.start;
  for (size_t first = 0, size = count; first < count; first += size) {
    // A Part Stays Well Within the Host's Message Limit; Rows Above It Halve the Part Until It Fits.
    size = std::min(size, count - first);
    auto columns = encode(first, size);
    while (columns.size() > part_bytes && size > 1) {
      size = (size + 1) / 2;
      columns = encode(first, size);
    }
    HostEvidenceSamplesAppendOptions options;
    if (start)
      options.start_at = dokime::detail::timestamp(*start);
    const auto placed = host().evidence.samples.append(execution(), known->second, static_cast<uint64_t>(times.interval.count()), size,
                                                       count - first, columns, move(options));
    start = dokime::detail::instant(placed) + times.interval * static_cast<int64_t>(size);
  }
}
string Context::resolve(const Declaration &declaration) const {
  if (!bindings_)
    throw invalid_argument("Resolve Declaration: Call From a Template Operation");
  const auto found = bindings_->identifiers.find(declaration.key);
  if (found == bindings_->identifiers.end())
    throw invalid_argument("Resolve Declaration: Supply a Member of This Template");
  return found->second;
}
string Context::frozen_step(const string &step, const string &operation) const {
  if (!bindings_)
    throw invalid_argument("Select Step " + step + ": Call From a Template Operation");
  return dokime::detail::frozen_step(test_case_, bindings_->template_id, step, operation);
}
dokime::plugin::PromptsCreateResponse Context::ask(dokime::detail::payloads::PromptDefinition definition) {
  if (!bindings_)
    throw invalid_argument("Create Prompt: Call From a Template Operation");
  const auto identity = build_identifier("", definition.metadata().identifier(), bindings_->template_id);
  definition.mutable_metadata()->set_identifier(identity);
  auto response = host().prompts.create(identity, definition);
  if (!response.accepted())
    throw PromptCancelled(definition.metadata().label());
  return response;
}
detail::Values Context::submit(const Prompt &form, const vector<dokime::detail::payloads::Parameter> &fields) {
  dokime::detail::payloads::PromptDefinition definition;
  *definition.mutable_metadata() = metadata(*form.identifier, form.label);
  definition.set_message(form.description);
  definition.mutable_fields()->Assign(fields.begin(), fields.end());
  return ask(move(definition)).values();
}
string Context::prompt(const string &question, const vector<string> &choices) {
  if (set<string>(choices.begin(), choices.end()).size() != choices.size())
    throw invalid_argument("Ask " + question + ": Give Each Choice a Label of Its Own");
  dokime::detail::payloads::PromptDefinition definition;
  *definition.mutable_metadata() = metadata("question", question);
  definition.set_message(question);
  definition.mutable_choices()->Assign(choices.begin(), choices.end());
  return ask(move(definition)).choice();
}
PromptCancelled::PromptCancelled(const string &label)
    : OperationError([&label] {
        harmos::model::Failure failure;
        failure.set_classification(harmos::CLASSIFICATION_PERMANENT);
        failure.set_code("prompt_cancelled");
        failure.set_message("Prompt " + label + ": The Operator Cancelled It");
        failure.set_action("Run the Step Again to Answer It");
        return failure;
      }()) {}
} // namespace dokime::templates

/* === Private Functions === */

/* === Entry Point === */
