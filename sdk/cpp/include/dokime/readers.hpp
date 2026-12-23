/* ***
 *
 * dokime-rust-workspace
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

/* === Imports === */

// Standard Library Imports
#include <algorithm>
#include <optional>
#include <stdexcept>
#include <string>

// Third Party Imports

// Local Imports
#include "dokime/detail/client.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

namespace dokime {
template <class T> class EvidencePages {
public:
  explicit EvidencePages(std::function<std::pair<std::vector<T>, std::string>(const std::string &)> fetch) : fetch_(std::move(fetch)) {}
  EvidencePages(EvidencePages &&) = default;
  EvidencePages(const EvidencePages &) = delete;
  void close() {
    finished_ = true;
    fetch_ = {};
  }
  std::optional<std::vector<T>> next() {
    if (finished_)
      return {};
    try {
      auto result = fetch_(token_);
      token_ = std::move(result.second);
      if (token_.empty())
        close();
      else if (!tokens_.insert(token_).second)
        throw std::runtime_error("Read Evidence Pages: Continue With a New Page Token");
      return std::move(result.first);
    } catch (...) {
      close();
      throw;
    }
  }
  /// The Remaining Rows Up to a Limit, or Every One Without It.
  std::vector<T> read(int limit = 0) {
    std::vector<T> rows;
    while (auto page = next()) {
      auto end = page->end();
      if (limit)
        end = page->begin() + static_cast<std::ptrdiff_t>(std::min(page->size(), static_cast<std::size_t>(limit) - rows.size()));
      rows.insert(rows.end(), std::make_move_iterator(page->begin()), std::make_move_iterator(end));
      if (limit && rows.size() == static_cast<std::size_t>(limit))
        break;
    }
    return rows;
  }

private:
  std::function<std::pair<std::vector<T>, std::string>(const std::string &)> fetch_;
  std::string token_;
  std::set<std::string> tokens_;
  bool finished_ = false;
};
template <class T> class RecordsQuery {
public:
  std::uint64_t count() {
    return page(1, "").count();
  }
  T last() {
    const auto result = page(1, "");
    if (!result.has_last())
      throw std::invalid_argument("Read Last Record: Append a Matching Record Before Reading It");
    return decode(result.last()).value;
  }
  /// The Selected Rows in Order; Without a Limit, Every One Is Read Into Memory, and pages() Reads Them in Parts.
  std::vector<RecordRow<T>> read(int limit = 0) {
    return pages(limit).read(limit);
  }
  EvidencePages<RecordRow<T>> pages(int page_size = 0) {
    if (page_size < 0)
      throw std::invalid_argument("Read Record Pages: Supply a Nonnegative Page Size");
    return EvidencePages<RecordRow<T>>([query = *this, page_size](const std::string &token) mutable {
      const auto result = query.page(page_size, token);
      std::vector<RecordRow<T>> rows;
      for (const auto &row : result.records())
        rows.push_back(query.decode(row));
      return std::make_pair(std::move(rows), result.next_page_token());
    });
  }

private:
  friend class Execution;
  RecordsQuery(std::shared_ptr<detail::ExecutionState> execution, std::string name, std::string step)
      : execution_(std::move(execution)), name_(std::move(name)), step_(std::move(step)) {
    if (name_.empty())
      throw std::invalid_argument("Read Records: Supply a Nonempty Record Type");
  }
  RecordsListResponse page(int size, const std::string &token) {
    detail::validate_schema(execution_, name_, templates::detail::shape<T>().row->full_name());
    client::EvidenceRecordsListOptions options;
    CapturedRecordSelection selection;
    selection.mutable_scope()->set_execution_id(execution_->detail.summary().execution_id());
    if (!step_.empty())
      selection.mutable_scope()->set_step_id(step_);
    options.at = at_;
    options.page.emplace().set_page_size(size);
    options.page->set_page_token(token);
    options.context = execution_->client->context();
    const auto result = execution_->client->transport->evidence.records.list(name_, {}, {}, selection, false, options);
    if (at_ && at_->SerializeAsString() != result.resolved_at().SerializeAsString())
      throw std::runtime_error("Read Records: Retain the Original Evidence Cut");
    at_ = result.resolved_at();
    return result;
  }
  RecordRow<T> decode(const CapturedRecord &row) const {
    if (row.record_type() != name_ || row.scope().execution_id() != execution_->detail.summary().execution_id())
      throw std::runtime_error("Decode Record: Select the Requested Execution and Record Type");
    return {row.record_id(),
            row.sequence(),
            detail::instant(row.timestamp()),
            detail::instant(row.received_at()),
            row.record_type(),
            row.schema_version(),
            row.source(),
            templates::detail::read<T>(row.payload())};
  }
  std::shared_ptr<detail::ExecutionState> execution_;
  std::string name_;
  std::string step_;
  std::optional<harmos::ReadCut> at_;
};
template <class T> class SamplesQuery {
public:
  std::uint64_t count() {
    if (between_.has_start() || between_.has_end()) {
      // The Host Counts a Whole Stream; a Time Window Is Counted From Its Pages.
      std::uint64_t total = 0;
      auto selected = pages();
      while (const auto rows = selected.next())
        total += rows->size();
      return total;
    }
    detail::validate_schema(execution_, name_, templates::detail::shape<T>().row->full_name());
    client::EvidenceSamplesCountOptions options;
    options.context = execution_->client->context();
    return execution_->client->transport->evidence.samples.count(execution_->detail.summary().execution_id(), name_, {}, options);
  }
  /// The Newest Selected Sample's Row.
  T last() {
    const auto result = page(1, "", true);
    if (result.samples().empty())
      throw std::invalid_argument("Read Last Sample: Capture a Sample Before Reading It");
    return decode(*result.samples().rbegin()).value;
  }
  EvidencePages<SampleRow<T>> pages(int page_size = 0) {
    if (page_size < 0)
      throw std::invalid_argument("Read Sample Pages: Supply a Nonnegative Page Size");
    return EvidencePages<SampleRow<T>>([query = *this, page_size](const std::string &token) mutable {
      const auto result = query.page(page_size, token);
      std::vector<SampleRow<T>> rows;
      for (const auto &sample : result.samples())
        rows.push_back(query.decode(sample));
      return std::make_pair(std::move(rows), result.next_page_token());
    });
  }
  /// The Selected Samples in Order; Without a Limit, Every One Is Read Into Memory, and pages() Reads Them in Parts.
  std::vector<SampleRow<T>> read(int limit = 0) {
    return pages(limit).read(limit);
  }

private:
  friend class Execution;
  SamplesQuery(std::shared_ptr<detail::ExecutionState> execution, std::string name, std::vector<std::string> fields,
               std::pair<std::optional<std::chrono::sys_time<std::chrono::nanoseconds>>,
                         std::optional<std::chrono::sys_time<std::chrono::nanoseconds>>>
                   between)
      : execution_(std::move(execution)), name_(std::move(name)), fields_(std::move(fields)) {
    if (name_.empty())
      throw std::invalid_argument("Read Samples: Supply a Nonempty Stream");
    if (between.first)
      *between_.mutable_start() = detail::timestamp(*between.first);
    if (between.second)
      *between_.mutable_end() = detail::timestamp(*between.second);
  }
  client::SamplesListResponse page(int size, const std::string &token, bool latest = false) {
    detail::validate_schema(execution_, name_, templates::detail::shape<T>().row->full_name());
    client::EvidenceSamplesListOptions options;
    options.page.emplace().set_page_size(size);
    options.page->set_page_token(token);
    options.at = at_;
    options.context = execution_->client->context();
    EvidenceScope scope;
    scope.set_execution_id(execution_->detail.summary().execution_id());
    const auto result =
        execution_->client->transport->evidence.samples.list(scope, {name_}, {}, fields_, {}, {}, between_, latest, options);
    if (at_ && at_->SerializeAsString() != result.resolved_at().SerializeAsString())
      throw std::runtime_error("Read Samples: Retain the Original Evidence Cut");
    at_ = result.resolved_at();
    return result;
  }
  SampleRow<T> decode(const client::TelemetrySample &row) const {
    if (row.stream() != name_ || row.scope().execution_id() != execution_->detail.summary().execution_id())
      throw std::runtime_error("Decode Sample: Select the Requested Execution and Stream");
    SampleRow<T> result{row.sample_id(),
                        row.sequence(),
                        detail::instant(row.timestamp()),
                        detail::instant(row.received_at()),
                        row.stream(),
                        row.schema_version(),
                        row.source(),
                        templates::detail::read<T>(row.payload()),
                        {}};
    for (const auto &[name, value] : row.values().values())
      result.values.emplace(name, detail::decode_scalar(value));
    return result;
  }
  std::shared_ptr<detail::ExecutionState> execution_;
  std::string name_;
  std::vector<std::string> fields_;
  model::Window between_;
  std::optional<harmos::ReadCut> at_;
};
} // namespace dokime

/* === Templates === */

namespace dokime {
template <class T> RecordsQuery<T> Execution::records(const std::optional<EvidenceName> &record, const std::string &step) {
  return RecordsQuery<T>(state_, stored(record ? *record : EvidenceName(T::record())), step.empty() ? step : frozen_step(step));
}

template <class T>
SamplesQuery<T> Execution::samples(const std::optional<EvidenceName> &stream, const std::vector<std::string> &fields,
                                   std::pair<std::optional<std::chrono::sys_time<std::chrono::nanoseconds>>,
                                             std::optional<std::chrono::sys_time<std::chrono::nanoseconds>>>
                                       between) {
  return SamplesQuery<T>(state_, stored(stream ? *stream : EvidenceName(T::stream())), fields, between);
}
} // namespace dokime

/* === Public Declarations === */
