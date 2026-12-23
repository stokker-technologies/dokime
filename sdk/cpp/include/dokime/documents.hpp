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
// pass them into the value that holds them.

// Standard Library Imports
#include <cstdint>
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
/* === Classes === */

/// One plotted value: its own y, optional z and colour, drawn against the plot's axes.
struct Trace {
  std::optional<Expression> y;
  std::optional<Expression> z{};
  std::optional<Expression> color{};
  ColorScale color_scale = COLOR_SCALE_UNSPECIFIED;
  TraceAxis axis = TRACE_AXIS_LEFT;
};

/// What a plot's `y` lists: a trace, or a value alone.
struct Plotted {
  Trace trace;
  Plotted(Trace trace) : trace(std::move(trace)) {}
  Plotted(Expression y) : trace{.y = std::move(y)} {}
};

/// One row or column of a grid chart: its key, label, order and optional group.
struct GridAxisEntry {
  std::string key;
  std::string label{};
  std::int32_t order = 0;
  std::optional<std::string> group{};
};

/// Marks the grid cell where row and column meet.
struct GridHighlight {
  Expression row;
  Expression column;
  std::string label{};
};

/// A horizontal line at an expression's value; `.value = 3.3` draws a constant.
struct ReferenceLine {
  Expression value;
  std::string label{};
  std::string color{};
};

/// A shaded range between min and max, or around a center within a tolerance.
struct ReferenceBand {
  std::optional<Expression> min{};
  std::optional<Expression> max{};
  std::optional<Expression> center{};
  std::optional<Expression> tolerance{};
  std::string label{};
  std::string color{};
};

/// A grid chart's row, column and frame bindings with their entries and highlights.
struct Grid {
  Expression row;
  Expression column;
  Expression frame;
  std::vector<GridAxisEntry> rows{};
  std::vector<GridAxisEntry> columns{};
  std::vector<GridHighlight> highlights{};
  std::string summary_label{};
};

struct TimeSeries {
  static constexpr PlotKind kind = PLOT_KIND_TIME_SERIES;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> series_by{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<std::uint32_t> display_points{};
  std::vector<ReferenceLine> reference_lines{};
  std::vector<ReferenceBand> reference_bands{};
  /// Records drawn as markers along the time axis, as in `.markers = {Trip::record()}`.
  std::vector<RecordName> markers{};
};

struct FrequencySeries {
  static constexpr PlotKind kind = PLOT_KIND_FREQUENCY_SERIES;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale x_scale = AXIS_SCALE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<double> sample_rate_hz{};
  std::optional<std::uint32_t> input_samples{};
  std::vector<ReferenceLine> reference_lines{};
  std::vector<ReferenceBand> reference_bands{};
};

struct Xy {
  static constexpr PlotKind kind = PLOT_KIND_XY;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  std::optional<Expression> x;
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> series_by{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale x_scale = AXIS_SCALE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<XyInterval> interval{};
  std::optional<std::uint32_t> display_points{};
  std::vector<ReferenceLine> reference_lines{};
  std::vector<ReferenceBand> reference_bands{};
};

struct Trajectory {
  static constexpr PlotKind kind = PLOT_KIND_TRAJECTORY;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  std::optional<Expression> x;
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> series_by{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  PlotStyle style = PLOT_STYLE_UNSPECIFIED;
  AxisScale x_scale = AXIS_SCALE_UNSPECIFIED;
  AxisScale y_scale = AXIS_SCALE_UNSPECIFIED;
  std::optional<std::uint32_t> display_points{};
  std::vector<ReferenceLine> reference_lines{};
  std::vector<ReferenceBand> reference_bands{};
};

/// A contour reads each trace's z over the plot's x and the trace's y.
struct Contour {
  static constexpr PlotKind kind = PLOT_KIND_CONTOUR;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  std::optional<Expression> x;
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  std::optional<Reduction> reduction{};
  ContourRender render = CONTOUR_RENDER_UNSPECIFIED;
  std::vector<ReferenceLine> reference_lines{};
  std::vector<ReferenceBand> reference_bands{};
};

/// A heat strip shows each cell's last value unless another reduction is chosen.
struct HeatStrip {
  static constexpr PlotKind kind = PLOT_KIND_HEAT_STRIP;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> cells{};
  std::optional<Expression> facet{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  std::optional<Reduction> reduction = REDUCTION_LAST;
};

struct GridChart {
  static constexpr PlotKind kind = PLOT_KIND_GRID_CHART;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  std::optional<Reduction> reduction{};
  std::optional<Grid> grid;
};

/// A bar per category of x; y aggregates choose each bar's height.
struct Bar {
  static constexpr PlotKind kind = PLOT_KIND_BAR;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  std::optional<Expression> x;
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> series_by{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  std::optional<BarArrangement> arrangement{};
  bool pareto = false;
};

/// A slice per category of x.
struct Pie {
  static constexpr PlotKind kind = PLOT_KIND_PIE;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  std::optional<Expression> x;
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  std::optional<double> hole{};
};

/// A histogram bins each trace's y.
struct Histogram {
  static constexpr PlotKind kind = PLOT_KIND_HISTOGRAM;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> series_by{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
  std::optional<std::uint32_t> bins{};
};

struct BoxPlot {
  static constexpr PlotKind kind = PLOT_KIND_BOX_PLOT;
  /// The plot's title; left empty, the first trace names it.
  std::string label{};
  /// A stable identifier; left empty, it derives from the label.
  std::string identifier{};
  /// One sentence on what the plot shows, under its title.
  std::string description{};
  /// The plotted values, one trace each; a value alone draws on the left axis.
  std::vector<Plotted> y;
  /// Wins over the units the plotted fields declare.
  std::string unit{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
  std::optional<Expression> series_by{};
  /// Keeps the rows every comparison holds for, as in `.filters = {Rail::field(&Rail::voltage) > 12.0}`.
  std::vector<Filter> filters{};
};

struct Tile {
  std::string label;
  Expression value;
  /// Wins over the unit the value's field declares.
  std::string unit{};
};

/// A card of headline values.
struct Summary {
  std::string label = "Summary";
  std::vector<Tile> tiles;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
};

/// A Markdown card.
struct Text {
  std::string label;
  std::string markdown;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
};

/// The execution's records.
struct Records {
  std::string label = "Records";
  std::string identifier{};
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
};

/// The execution's traceability evidence.
struct Traceability {
  std::string label = "Traceability";
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
};

struct Layout;
namespace detail {
template <class T>
concept Plot = requires { T::kind; };
template <Plot T> wire::Card card(const T &value);
wire::Card card(const Summary &value);
wire::Card card(const Text &value);
wire::Card card(const Records &value);
wire::Card card(const Traceability &value);
wire::Card card(const Layout &value);
// Every Value a Section Can Place States How Many Columns and Rows It Spans.
template <class T>
concept Placed = requires(const T &value) {
  value.columns;
  value.rows;
};
} // namespace detail

/// What a section or layout places: any plot, `Summary`, `Text`, `Records`, `Traceability` or a nested `Layout`.
class Card {
public:
  template <detail::Placed T> Card(const T &value) : message(detail::card(value)) {}
  detail::wire::Card message;
};

/// A borderless grid: its cards fill columns of relative widths left to right, then wrap onto the next row.
/// No widths stacks the cards in one column; `.widths = {1, 1}` sets two cards side by side.
struct Layout {
  /// Relative column widths; `{2, 1}` gives the first column two thirds of the width.
  std::vector<std::uint32_t> widths{};
  std::vector<Card> cards;
  /// The columns the card spans: of twelve in a section, or of its layout's widths.
  std::optional<std::uint32_t> columns{};
  /// The rows the card spans in its section or layout.
  std::optional<std::uint32_t> rows{};
};

/// Repeats a section once per distinct value, labelled from the template.
struct Repeat {
  Expression value;
  std::string label_template{};
  std::optional<Expression> order_by{};
};

/// A titled group of cards and nested sections, optionally repeated once per distinct value.
struct Section {
  std::string label;
  std::string identifier{};
  std::vector<Card> cards{};
  std::vector<Section> sections{};
  std::optional<Repeat> repeat{};
  /// Starts the section closed; readers can still open and close every section.
  bool collapsed = false;
};

struct Document {
  std::string label;
  std::string identifier{};
  std::vector<Section> sections;
};

namespace detail {
wire::Trace trace(const Trace &value);
wire::GridChart grid(const Grid &value);
wire::ReferenceLine reference(const ReferenceLine &value);
wire::ReferenceBand reference(const ReferenceBand &value);
wire::model::Section section(const Section &value);
/// Also warns about a card whose identity an earlier card already claims.
wire::Document document(const Document &value);
std::string title(const Expression &value);
Metadata metadata(const std::string &label, const std::string &identifier = {});
/// Records a card's spans; a card declaring neither fills its row.
void place(wire::Card &card, const std::optional<std::uint32_t> &columns, const std::optional<std::uint32_t> &rows);

/// The one encoder of every plot kind: each kind's struct lists only the fields it draws.
template <Plot T> wire::Card card(const T &value) {
  wire::Card card;
  auto &plot = *card.mutable_plot();
  plot.set_kind(T::kind);
  auto label = value.label;
  if (label.empty() && !value.y.empty()) {
    const auto &first = value.y.front().trace;
    label = title(first.z ? *first.z : first.y.value_or(Expression()));
  }
  if constexpr (requires { value.x; }) {
    if (value.x) {
      *plot.mutable_x() = value.x->message;
      if (label.empty())
        label = title(*value.x);
    }
  }
  *plot.mutable_metadata() = metadata(label.empty() ? "Plot" : label, value.identifier);
  plot.mutable_metadata()->set_description(value.description);
  for (const auto &plotted : value.y)
    *plot.add_traces() = trace(plotted.trace);
  for (const auto &filter : value.filters)
    *plot.add_filters() = filter.message;
  plot.set_unit(value.unit);
  if constexpr (requires { value.series_by; })
    if (value.series_by)
      *plot.mutable_series_by() = value.series_by->message;
  if constexpr (requires { value.cells; })
    if (value.cells)
      *plot.mutable_cell() = value.cells->message;
  if constexpr (requires { value.facet; })
    if (value.facet)
      *plot.mutable_facet() = value.facet->message;
  if constexpr (requires { value.style; })
    plot.set_style(value.style);
  if constexpr (requires { value.x_scale; })
    plot.set_x_scale(value.x_scale);
  if constexpr (requires { value.y_scale; })
    plot.set_y_scale(value.y_scale);
  if constexpr (requires { value.interval; })
    if (value.interval)
      plot.set_interval(*value.interval);
  if constexpr (requires { value.display_points; })
    if (value.display_points)
      plot.set_display_points(*value.display_points);
  if constexpr (requires { value.sample_rate_hz; })
    if (value.sample_rate_hz)
      plot.set_sample_rate_hz(*value.sample_rate_hz);
  if constexpr (requires { value.input_samples; })
    if (value.input_samples)
      plot.set_input_samples(*value.input_samples);
  if constexpr (requires { value.reference_lines; })
    for (const auto &line : value.reference_lines)
      *plot.add_reference_lines() = reference(line);
  if constexpr (requires { value.reference_bands; })
    for (const auto &band : value.reference_bands)
      *plot.add_reference_bands() = reference(band);
  if constexpr (requires { value.markers; })
    for (const auto &marker : value.markers)
      plot.add_marker_records(marker.identifier);
  if constexpr (requires { value.reduction; })
    if (value.reduction)
      plot.set_reduction(*value.reduction);
  if constexpr (requires { value.render; })
    plot.set_render(value.render);
  if constexpr (requires { value.grid; })
    if (value.grid)
      *plot.mutable_grid() = grid(*value.grid);
  if constexpr (requires { value.arrangement; })
    if (value.arrangement)
      plot.set_arrangement(*value.arrangement);
  if constexpr (requires { value.pareto; })
    plot.set_pareto(value.pareto);
  if constexpr (requires { value.hole; })
    if (value.hole)
      plot.set_hole(*value.hole);
  if constexpr (requires { value.bins; })
    if (value.bins)
      plot.set_histogram_bins(*value.bins);
  *card.mutable_metadata() = plot.metadata();
  place(card, value.columns, value.rows);
  return card;
}
} // namespace detail

/* === Templates === */

/* === Public Declarations === */
} // namespace dokime::documents
