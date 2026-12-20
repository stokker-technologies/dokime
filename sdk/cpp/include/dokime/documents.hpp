/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#pragma once

// Document, Section, Card, Plot and Trace Values
//
// Each value is an aggregate with named fields. Build standalone values with designated initializers, then
// pass them into the value that holds them; every value converts into its canonical message.

// Standard Library Imports
#include <cctype>
#include <cstdint>
#include <iostream>
#include <map>
#include <optional>
#include <string>
#include <vector>

// Third Party Imports

// Local Imports
#include "dokime/expressions.hpp"
#include "dokime/messages.hpp"

/* === Macros === */

/* === Constants === */

/* === Types === */

namespace dokime::documents {

using authoring::Expression;

/* === Private Declarations === */

namespace detail {

inline Metadata metadata(const std::string &label, const std::string &id = {}) {
  Metadata value;
  value.set_label(label);
  if (!id.empty()) {
    value.set_identifier(id);
    return value;
  }
  std::string identifier;
  std::string word;
  const auto flush = [&] {
    if (word.empty())
      return;
    if (!identifier.empty())
      identifier.push_back('.');
    identifier += word;
    word.clear();
  };
  for (const unsigned char character : label) {
    if (std::isalnum(character))
      word.push_back(static_cast<char>(std::tolower(character)));
    else
      flush();
  }
  flush();
  value.set_identifier(std::move(identifier));
  return value;
}

inline std::string label(const DataExpression &value) {
  if (!value.label().empty())
    return value.label();
  if (value.has_stream())
    return value.stream().field();
  if (value.has_record())
    return value.record().field();
  if (value.has_transform() && value.transform().has_input())
    return label(value.transform().input());
  if (value.has_aggregate() && value.aggregate().has_input())
    return label(value.aggregate().input());
  return "Value";
}

/// Records a card's spans; a card declaring neither fills its row.
inline void place(Card &card, const std::optional<std::uint32_t> &columns, const std::optional<std::uint32_t> &rows) {
  if (!columns && !rows)
    return;
  card.mutable_layout()->set_columns(columns.value_or(0));
  card.mutable_layout()->set_rows(rows.value_or(0));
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
inline void warn_duplicate_cards(const dokime::Document &document) {
  std::map<std::string, std::string> claimed;
  std::vector<const model::Section *> pending;
  for (auto section = document.sections().rbegin(); section != document.sections().rend(); ++section)
    pending.push_back(&*section);
  while (!pending.empty()) {
    const auto *section = pending.back();
    pending.pop_back();
    for_each_leaf(section->cards(), [&](const Card &card) {
      const auto &identity = card.metadata().identifier();
      if (identity.empty())
        return;
      const auto [first, inserted] = claimed.emplace(identity, section->metadata().label());
      if (!inserted) {
        const auto &title = card.metadata().label().empty() ? identity : card.metadata().label();
        std::cerr << "Give Card \"" << title << "\" in Section \"" << section->metadata().label()
                  << "\" a Distinct Title or ID: a Card in Section \"" << first->second << "\" Already Uses \"" << identity << "\"\n";
      }
    });
    for (auto child = section->sections().rbegin(); child != section->sections().rend(); ++child)
      pending.push_back(&*child);
  }
}

template <class Message> void assign(Message &message, DataExpression *(Message::*field)(), const std::optional<Expression> &value) {
  if (value)
    *(message.*field)() = value->message;
}

} // namespace detail

/* === Classes === */

/// One plotted value: its own y, optional z and colour, drawn against the plot's axes.
struct Trace {
  std::optional<Expression> y;
  std::optional<Expression> z;
  std::optional<Expression> color;
  ColorScale color_scale = COLOR_SCALE_THERMAL;
  TraceAxis axis = TRACE_AXIS_LEFT;

  operator dokime::Trace() const {
    dokime::Trace message;
    detail::assign(message, &dokime::Trace::mutable_y, y);
    detail::assign(message, &dokime::Trace::mutable_z, z);
    detail::assign(message, &dokime::Trace::mutable_color, color);
    if (color)
      message.set_color_scale(color_scale);
    message.set_axis(axis);
    return message;
  }
};

/// One row or column of a grid chart: its key, label, order and optional group.
struct GridAxisEntry {
  std::string key;
  std::string label;
  std::int32_t order = 0;
  std::optional<std::string> group;

  operator dokime::GridAxisEntry() const {
    dokime::GridAxisEntry message;
    message.set_key(key);
    message.set_label(label);
    message.set_order(order);
    if (group)
      message.set_group(*group);
    return message;
  }
};

/// Marks the grid cell where row and column meet.
struct GridHighlight {
  Expression row;
  Expression column;
  std::string label;

  operator dokime::GridHighlight() const {
    dokime::GridHighlight message;
    *message.mutable_row() = row.message;
    *message.mutable_column() = column.message;
    message.set_label(label);
    return message;
  }
};

/// A horizontal line at an expression's value; `literal(3.3)` draws a constant.
struct ReferenceLine {
  Expression value;
  std::string label;
  std::string color;

  operator dokime::ReferenceLine() const {
    dokime::ReferenceLine message;
    *message.mutable_value() = value.message;
    message.set_label(label);
    message.set_color(color);
    return message;
  }
};

/// A shaded range between min and max, or around a center within a tolerance.
struct ReferenceBand {
  std::optional<Expression> min;
  std::optional<Expression> max;
  std::optional<Expression> center;
  std::optional<Expression> tolerance;
  std::string label;
  std::string color;

  operator dokime::ReferenceBand() const {
    dokime::ReferenceBand message;
    detail::assign(message, &dokime::ReferenceBand::mutable_min, min);
    detail::assign(message, &dokime::ReferenceBand::mutable_max, max);
    detail::assign(message, &dokime::ReferenceBand::mutable_center, center);
    detail::assign(message, &dokime::ReferenceBand::mutable_tolerance, tolerance);
    message.set_label(label);
    message.set_color(color);
    return message;
  }
};

/// A grid chart's row, column and frame bindings with their entries and highlights.
struct Grid {
  Expression row;
  Expression column;
  Expression frame;
  std::vector<GridAxisEntry> rows;
  std::vector<GridAxisEntry> columns;
  std::vector<GridHighlight> highlights;
  std::string summary_label;

  operator dokime::GridChart() const {
    dokime::GridChart message;
    *message.mutable_row() = row.message;
    *message.mutable_column() = column.message;
    *message.mutable_frame() = frame.message;
    for (const auto &entry : rows)
      *message.add_rows() = entry;
    for (const auto &entry : columns)
      *message.add_columns() = entry;
    for (const auto &highlight : highlights)
      *message.add_highlights() = highlight;
    message.set_summary_label(summary_label);
    return message;
  }
};

namespace detail {

/// The fields every plot kind shares; the title falls back to the first trace, then x.
inline dokime::Plot plot(PlotKind kind, const std::string &name, const std::string &id, const std::string &description, const Expression *x,
                         const std::vector<Trace> &y, const std::string &unit, const std::vector<DocumentFilter> &filters) {
  dokime::Plot message;
  message.set_kind(kind);
  std::string title = name;
  if (title.empty()) {
    if (!y.empty() && (y.front().z || y.front().y))
      title = label((y.front().z ? *y.front().z : *y.front().y).message);
    else if (x)
      title = label(x->message);
    else
      title = "Plot";
  }
  *message.mutable_metadata() = metadata(title, id);
  message.mutable_metadata()->set_description(description);
  for (const auto &trace : y)
    *message.add_traces() = trace;
  if (x)
    *message.mutable_x() = x->message;
  message.mutable_filters()->Assign(filters.begin(), filters.end());
  message.set_unit(unit);
  return message;
}

/// A plot card placed by its span.
template <class Plot> Card card(const Plot &plot, std::optional<std::uint32_t> columns, std::optional<std::uint32_t> rows) {
  Card card;
  *card.mutable_plot() = plot;
  *card.mutable_metadata() = card.plot().metadata();
  place(card, columns, rows);
  return card;
}

} // namespace detail

struct TimeSeries {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> series_by;
  std::vector<DocumentFilter> filters;
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<std::uint32_t> display_points;
  std::vector<ReferenceLine> reference_lines;
  std::vector<ReferenceBand> reference_bands;
  /// Record kinds drawn as markers along the time axis.
  std::vector<std::string> markers;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_TIME_SERIES, label, id, description, nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_series_by, series_by);
    message.set_style(style);
    message.set_y_scale(y_scale);
    if (display_points)
      message.set_display_points(*display_points);
    for (const auto &line : reference_lines)
      *message.add_reference_lines() = line;
    for (const auto &band : reference_bands)
      *message.add_reference_bands() = band;
    message.mutable_marker_records()->Assign(markers.begin(), markers.end());
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

struct FrequencySeries {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::vector<DocumentFilter> filters;
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale x_scale = AXIS_SCALE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<double> sample_rate_hz;
  std::optional<std::uint32_t> input_samples;
  std::vector<ReferenceLine> reference_lines;
  std::vector<ReferenceBand> reference_bands;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_FREQUENCY_SERIES, label, id, description, nullptr, y, unit, filters);
    message.set_style(style);
    message.set_x_scale(x_scale);
    message.set_y_scale(y_scale);
    if (sample_rate_hz)
      message.set_sample_rate_hz(*sample_rate_hz);
    if (input_samples)
      message.set_input_samples(*input_samples);
    for (const auto &line : reference_lines)
      *message.add_reference_lines() = line;
    for (const auto &band : reference_bands)
      *message.add_reference_bands() = band;
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

struct Xy {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  std::optional<Expression> x;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> series_by;
  std::vector<DocumentFilter> filters;
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale x_scale = AXIS_SCALE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<XyInterval> interval;
  std::optional<std::uint32_t> display_points;
  std::vector<ReferenceLine> reference_lines;
  std::vector<ReferenceBand> reference_bands;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_XY, label, id, description, x ? &*x : nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_series_by, series_by);
    message.set_style(style);
    message.set_x_scale(x_scale);
    message.set_y_scale(y_scale);
    if (interval)
      message.set_interval(*interval);
    if (display_points)
      message.set_display_points(*display_points);
    for (const auto &line : reference_lines)
      *message.add_reference_lines() = line;
    for (const auto &band : reference_bands)
      *message.add_reference_bands() = band;
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

struct Trajectory {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  std::optional<Expression> x;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> series_by;
  std::vector<DocumentFilter> filters;
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale x_scale = AXIS_SCALE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<std::uint32_t> display_points;
  std::vector<ReferenceLine> reference_lines;
  std::vector<ReferenceBand> reference_bands;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_TRAJECTORY, label, id, description, x ? &*x : nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_series_by, series_by);
    message.set_style(style);
    message.set_x_scale(x_scale);
    message.set_y_scale(y_scale);
    if (display_points)
      message.set_display_points(*display_points);
    for (const auto &line : reference_lines)
      *message.add_reference_lines() = line;
    for (const auto &band : reference_bands)
      *message.add_reference_bands() = band;
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

/// A contour reads each trace's z over the plot's x and the trace's y.
struct Contour {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  std::optional<Expression> x;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::vector<DocumentFilter> filters;
  std::optional<Reduction> reduction;
  ContourRender render = CONTOUR_RENDER_UNSPECIFIED;
  std::vector<ReferenceLine> reference_lines;
  std::vector<ReferenceBand> reference_bands;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_CONTOUR, label, id, description, x ? &*x : nullptr, y, unit, filters);
    if (reduction)
      message.set_reduction(*reduction);
    message.set_render(render);
    for (const auto &line : reference_lines)
      *message.add_reference_lines() = line;
    for (const auto &band : reference_bands)
      *message.add_reference_bands() = band;
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

/// A heat strip shows each cell's last value unless another reduction is chosen.
struct HeatStrip {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> cells;
  std::optional<Expression> facet;
  std::vector<DocumentFilter> filters;
  std::optional<Reduction> reduction = REDUCTION_LAST;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_HEAT_STRIP, label, id, description, nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_cell, cells);
    detail::assign(message, &dokime::Plot::mutable_facet, facet);
    if (reduction)
      message.set_reduction(*reduction);
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

struct GridChart {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::vector<DocumentFilter> filters;
  std::optional<Reduction> reduction;
  std::optional<Grid> grid;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_GRID_CHART, label, id, description, nullptr, y, unit, filters);
    if (reduction)
      message.set_reduction(*reduction);
    if (grid)
      *message.mutable_grid() = *grid;
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

/// A bar per category of x; y aggregates choose each bar's height.
struct Bar {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  std::optional<Expression> x;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> series_by;
  std::vector<DocumentFilter> filters;
  std::optional<BarArrangement> arrangement;
  bool pareto = false;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_BAR, label, id, description, x ? &*x : nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_series_by, series_by);
    if (arrangement)
      message.set_arrangement(*arrangement);
    message.set_pareto(pareto);
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

/// A slice per category of x.
struct Pie {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  std::optional<Expression> x;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::vector<DocumentFilter> filters;
  std::optional<double> hole;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_PIE, label, id, description, x ? &*x : nullptr, y, unit, filters);
    if (hole)
      message.set_hole(*hole);
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

/// A histogram bins each trace's y.
struct Histogram {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> series_by;
  std::vector<DocumentFilter> filters;
  std::optional<std::uint32_t> bins;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_HISTOGRAM, label, id, description, nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_series_by, series_by);
    if (bins)
      message.set_histogram_bins(*bins);
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

struct BoxPlot {
  /// The plot's title; left empty, the first trace names it.
  std::string label;
  /// A stable identifier; left empty, it derives from the label.
  std::string id;
  /// One sentence on what the plot shows, under its title.
  std::string description;
  /// The plotted values, one trace each.
  std::vector<Trace> y;
  std::string unit;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;
  std::optional<Expression> series_by;
  std::vector<DocumentFilter> filters;

  operator dokime::Plot() const {
    auto message = detail::plot(PLOT_KIND_BOX_PLOT, label, id, description, nullptr, y, unit, filters);
    detail::assign(message, &dokime::Plot::mutable_series_by, series_by);
    return message;
  }

  operator Card() const {
    return detail::card(*this, columns, rows);
  }
};

struct Tile {
  std::string label;
  Expression value;
  std::string unit;
};

/// A card of headline values.
struct Summary {
  std::string label = "Summary";
  std::vector<Tile> tiles;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;

  operator Card() const {
    Card card;
    *card.mutable_metadata() = detail::metadata(label);
    auto *summary = card.mutable_summary();
    for (const auto &tile : tiles) {
      auto *message = summary->add_tiles();
      *message->mutable_metadata() = detail::metadata(tile.label);
      *message->mutable_value() = tile.value.message;
      message->set_unit(tile.unit);
    }
    detail::place(card, columns, rows);
    return card;
  }
};

/// A Markdown card.
struct Text {
  std::string label;
  std::string markdown;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;

  operator Card() const {
    Card card;
    *card.mutable_metadata() = detail::metadata(label);
    card.set_markdown(markdown);
    detail::place(card, columns, rows);
    return card;
  }
};

/// The execution's records.
struct Records {
  std::string label = "Records";
  std::string id;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;

  operator Card() const {
    Card card;
    *card.mutable_metadata() = detail::metadata(label, id);
    card.set_evidence(EVIDENCE_CARD_RECORDS);
    detail::place(card, columns, rows);
    return card;
  }
};

/// The execution's traceability evidence.
struct Traceability {
  std::string label = "Traceability";
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;

  operator Card() const {
    Card card;
    *card.mutable_metadata() = detail::metadata(label);
    card.set_evidence(EVIDENCE_CARD_TRACEABILITY);
    detail::place(card, columns, rows);
    return card;
  }
};

/// A borderless grid: its cards fill columns of relative widths left to right, then wrap onto the next row.
/// No widths stacks the cards in one column; `.widths = {1, 1}` sets two cards side by side.
struct Layout {
  /// Relative column widths; `{2, 1}` gives the first column two thirds of the width.
  std::vector<std::uint32_t> widths;
  std::vector<Card> cards;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns;
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows;

  operator Card() const {
    Card card;
    auto *layout = card.mutable_arrangement();
    layout->mutable_widths()->Assign(widths.begin(), widths.end());
    layout->mutable_cards()->Assign(cards.begin(), cards.end());
    detail::place(card, columns, rows);
    return card;
  }
};

/// Repeats a section once per distinct value, labelled from the template.
struct Repeat {
  Expression value;
  std::string label_template;
  std::optional<Expression> order_by;
};

/// A titled group of cards and nested sections, optionally repeated once per distinct value.
struct Section {
  std::string label;
  std::string id;
  std::vector<Card> cards;
  std::vector<Section> sections;
  std::optional<Repeat> repeat;
  /// Starts the section closed; readers can still open and close every section.
  bool collapsed = false;

  operator model::Section() const {
    model::Section message;
    *message.mutable_metadata() = detail::metadata(label, id);
    message.set_collapsed(collapsed);
    message.mutable_cards()->Assign(cards.begin(), cards.end());
    for (const auto &section : sections)
      *message.add_sections() = section;
    if (repeat) {
      auto *target = message.mutable_repeat();
      *target->mutable_value() = repeat->value.message;
      target->set_label_template(repeat->label_template);
      detail::assign(*target, &SectionRepeat::mutable_order_by, repeat->order_by);
    }
    return message;
  }
};

struct Document {
  std::string label;
  std::string id;
  std::vector<Section> sections;

  operator dokime::Document() const {
    dokime::Document message;
    *message.mutable_metadata() = detail::metadata(label, id);
    for (const auto &section : sections)
      *message.add_sections() = section;
    detail::warn_duplicate_cards(message);
    return message;
  }
};

/* === Templates === */

/* === Public Declarations === */

} // namespace dokime::documents
