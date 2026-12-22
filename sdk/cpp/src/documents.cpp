/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Imports === */

#include "dokime/documents.hpp"
#include <cctype>
#include <iostream>
#include <map>

using std::map;
using std::optional;
using std::string;
using std::uint32_t;
using std::vector;

/* === Macros === */

/* === Constants === */

/* === Types === */

/* === Classes === */

/* === Templates === */

/* === Public Functions === */

namespace dokime::documents::detail {
namespace {
string title(const wire::DataExpression &value) {
  if (!value.label().empty())
    return value.label();
  if (value.has_stream())
    return value.stream().field();
  if (value.has_record())
    return value.record().field();
  if (value.has_transform())
    return title(value.transform().input());
  if (value.has_aggregate())
    return title(value.aggregate().input());
  return {};
}

/// Calls `visit` with every card in `cards`, looking through layouts, depth first.
template <class Cards, class Visit> void for_each_leaf(const Cards &cards, const Visit &visit) {
  for (const auto &card : cards) {
    if (card.has_arrangement())
      for_each_leaf(card.arrangement().cards(), visit);
    else
      visit(card);
  }
}

/// Warns about a card whose identity an earlier card already claims, naming both cards' sections.
void warn_duplicate_cards(const wire::model::Section &section, map<string, string> &claimed) {
  const auto &owner = section.metadata().label();
  for_each_leaf(section.cards(), [&](const wire::Card &card) {
    const auto &identity = card.metadata().identifier();
    if (identity.empty())
      return;
    const auto [first, inserted] = claimed.emplace(identity, owner);
    if (!inserted) {
      const auto &label = card.metadata().label().empty() ? identity : card.metadata().label();
      std::cerr << "Give Card \"" << label << "\" in Section \"" << owner << "\" a Distinct Label or Identifier: a Card in Section \""
                << first->second << "\" Already Uses \"" << identity << "\"\n";
    }
  });
  for (const auto &child : section.sections())
    warn_duplicate_cards(child, claimed);
}

wire::Card evidence(EvidenceCard kind, Metadata metadata, const optional<uint32_t> &columns, const optional<uint32_t> &rows) {
  wire::Card card;
  *card.mutable_metadata() = std::move(metadata);
  card.set_evidence(kind);
  place(card, columns, rows);
  return card;
}
} // namespace

string title(const Expression &value) {
  if (!value.message.label().empty() || value.title.empty()) {
    const auto label = title(value.message);
    return label.empty() ? "Value" : label;
  }
  return value.title;
}

Metadata metadata(const string &label, const string &identifier) {
  Metadata value;
  value.set_label(label);
  auto derived = identifier;
  for (const unsigned char character : label) {
    if (!identifier.empty())
      break;
    if (std::isalnum(character))
      derived.push_back(static_cast<char>(std::tolower(character)));
    else if (!derived.empty() && derived.back() != '.')
      derived.push_back('.');
  }
  if (identifier.empty() && derived.ends_with('.'))
    derived.pop_back();
  value.set_identifier(std::move(derived));
  return value;
}

void place(wire::Card &card, const optional<uint32_t> &columns, const optional<uint32_t> &rows) {
  if (!columns && !rows)
    return;
  card.mutable_layout()->set_columns(columns.value_or(0));
  card.mutable_layout()->set_rows(rows.value_or(0));
}

wire::Trace trace(const Trace &value) {
  wire::Trace message;
  if (value.y)
    *message.mutable_y() = value.y->message;
  if (value.z)
    *message.mutable_z() = value.z->message;
  if (value.color) {
    *message.mutable_color() = value.color->message;
    message.set_color_scale(value.color_scale);
  }
  message.set_axis(value.axis);
  return message;
}

wire::GridChart grid(const Grid &value) {
  wire::GridChart message;
  *message.mutable_row() = value.row.message;
  *message.mutable_column() = value.column.message;
  *message.mutable_frame() = value.frame.message;
  const auto entries = [](const vector<GridAxisEntry> &values, auto &target) {
    for (const auto &entry : values) {
      auto *item = target.Add();
      item->set_key(entry.key);
      item->set_label(entry.label);
      item->set_order(entry.order);
      if (entry.group)
        item->set_group(*entry.group);
    }
  };
  entries(value.rows, *message.mutable_rows());
  entries(value.columns, *message.mutable_columns());
  for (const auto &highlight : value.highlights) {
    auto *item = message.add_highlights();
    *item->mutable_row() = highlight.row.message;
    *item->mutable_column() = highlight.column.message;
    item->set_label(highlight.label);
  }
  message.set_summary_label(value.summary_label);
  return message;
}

wire::ReferenceLine reference(const ReferenceLine &value) {
  wire::ReferenceLine message;
  *message.mutable_value() = value.value.message;
  message.set_label(value.label);
  message.set_color(value.color);
  return message;
}

wire::ReferenceBand reference(const ReferenceBand &value) {
  wire::ReferenceBand message;
  if (value.min)
    *message.mutable_min() = value.min->message;
  if (value.max)
    *message.mutable_max() = value.max->message;
  if (value.center)
    *message.mutable_center() = value.center->message;
  if (value.tolerance)
    *message.mutable_tolerance() = value.tolerance->message;
  message.set_label(value.label);
  message.set_color(value.color);
  return message;
}

wire::Card card(const Summary &value) {
  wire::Card card;
  *card.mutable_metadata() = metadata(value.label);
  auto *summary = card.mutable_summary();
  for (const auto &tile : value.tiles) {
    auto *item = summary->add_tiles();
    *item->mutable_metadata() = metadata(tile.label);
    *item->mutable_value() = tile.value.message;
    item->set_unit(tile.unit);
  }
  place(card, value.columns, value.rows);
  return card;
}

wire::Card card(const Text &value) {
  wire::Card card;
  *card.mutable_metadata() = metadata(value.label);
  card.set_markdown(value.markdown);
  place(card, value.columns, value.rows);
  return card;
}

wire::Card card(const Records &value) {
  return evidence(EVIDENCE_CARD_RECORDS, metadata(value.label, value.identifier), value.columns, value.rows);
}

wire::Card card(const Traceability &value) {
  return evidence(EVIDENCE_CARD_TRACEABILITY, metadata(value.label), value.columns, value.rows);
}

wire::Card card(const Layout &value) {
  wire::Card card;
  auto *layout = card.mutable_arrangement();
  layout->mutable_widths()->Assign(value.widths.begin(), value.widths.end());
  for (const auto &item : value.cards)
    *layout->add_cards() = item.message;
  place(card, value.columns, value.rows);
  return card;
}

wire::model::Section section(const Section &value) {
  wire::model::Section message;
  *message.mutable_metadata() = metadata(value.label, value.identifier);
  message.set_collapsed(value.collapsed);
  for (const auto &card : value.cards)
    *message.add_cards() = card.message;
  for (const auto &child : value.sections)
    *message.add_sections() = section(child);
  if (value.repeat) {
    auto *repeat = message.mutable_repeat();
    *repeat->mutable_value() = value.repeat->value.message;
    repeat->set_label_template(value.repeat->label_template);
    if (value.repeat->order_by)
      *repeat->mutable_order_by() = value.repeat->order_by->message;
  }
  return message;
}

wire::Document document(const Document &value) {
  wire::Document message;
  *message.mutable_metadata() = metadata(value.label, value.identifier);
  map<string, string> claimed;
  for (const auto &child : value.sections) {
    *message.add_sections() = section(child);
    warn_duplicate_cards(*message.sections().rbegin(), claimed);
  }
  return message;
}
} // namespace dokime::documents::detail

/* === Private Functions === */

/* === Entry Point === */
