/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

#include "dokime/documents.hpp"
#include "dokime/expressions.hpp"
#include "dokime/plugin.hpp"
#include <algorithm>
#include <catch2/catch_test_macros.hpp>
#include <chrono>
#include <iostream>
#include <sstream>
#include <type_traits>
namespace wire = dokime::detail::payloads;
using dokime::AGGREGATE_MEDIAN;
using dokime::ARITHMETIC_OPERATOR_SUBTRACT;
using dokime::CONTOUR_RENDER_BANDS;
using dokime::REDUCTION_MAX;
using dokime::REDUCTION_MEAN;
using std::find_if;
using std::invalid_argument;

TEST_CASE("Telemetry at Records Preserves Owned Operands and Optional Tolerance") {
  const auto input = dokime::documents::field("readings", "value");
  const auto sampled = input.at("status");
  const auto bounded = input.at("status", std::chrono::milliseconds(500));
  wire::DataExpression decoded;
  REQUIRE(decoded.ParseFromString(bounded.message.SerializeAsString()));
  REQUIRE_FALSE(sampled.message.transform().at().has_within_s());
  REQUIRE(decoded.transform().at().within_s() == 0.5);
  REQUIRE(decoded.transform().at().record_type() == "status");
  REQUIRE(sampled.detail("event").message.transform().detail() == "event");
  REQUIRE_THROWS_AS(input.at("status", std::chrono::seconds(-1)), invalid_argument);
}

namespace {
struct ScanParameters {
  double target = 20.0;
  double tolerance = 0.5;
  static std::vector<dokime::templates::Parameter> definition() {
    using dokime::templates::Parameter;
    return {Parameter::of<&ScanParameters::target>("Target", {.identifier = "goal"}),
            Parameter::of<&ScanParameters::tolerance>("Tolerance")};
  }
};
} // namespace

TEST_CASE("Documents Preserve Composed Plot Operands") {
  using namespace dokime::documents;
  using dokime::templates::parameter;
  auto input = field("scan", "temperature");
  const ReferenceBand band{.center = parameter(&ScanParameters::target), .tolerance = parameter(&ScanParameters::tolerance)};
  const Contour surface{
      .label = "Temperature Map",
      .identifier = "temperature.map",
      .x = field("scan", "position_x"),
      .y = {Trace{.y = field("scan", "position_y"), .z = input * 2 - 1}},
      .reduction = REDUCTION_MEAN,
      .render = CONTOUR_RENDER_BANDS,
      .reference_bands = {band},
  };
  const Section map{.label = "Map", .cards = {surface, Records{}}};
  const auto document = dokime::documents::detail::document({.label = "Scan", .sections = {map}});
  input.message.mutable_stream()->set_field("changed");
  wire::Document decoded;
  REQUIRE(decoded.ParseFromString(document.SerializeAsString()));
  REQUIRE(decoded.metadata().identifier() == "scan");
  REQUIRE(decoded.sections(0).metadata().identifier() == "map");
  const auto &captured = decoded.sections(0).cards(0).plot();
  REQUIRE(captured.metadata().identifier() == "temperature.map");
  REQUIRE(captured.traces_size() == 1);
  REQUIRE(captured.traces(0).y().stream().field() == "position_y");
  REQUIRE(captured.traces(0).z().arithmetic().left().arithmetic().left().stream().field() == "temperature");
  REQUIRE(captured.traces(0).z().arithmetic().operator_() == ARITHMETIC_OPERATOR_SUBTRACT);
  REQUIRE((input - input.median()).message.arithmetic().right().aggregate().kind() == AGGREGATE_MEDIAN);
  REQUIRE((2.0 / input).message.arithmetic().left().literal().number() == 2.0);
  REQUIRE(captured.reference_bands(0).center().parameter() == "goal");
  REQUIRE(captured.reference_bands(0).tolerance().parameter() == "tolerance");
  REQUIRE(parameter(&ScanParameters::target).title == "Target");
  REQUIRE(decoded.sections(0).cards(1).evidence() == dokime::EVIDENCE_CARD_RECORDS);
  const auto grid =
      Card(GridChart{
               .y = {field("scan", "value")},
               .reduction = REDUCTION_MAX,
               .grid = Grid{.row = field("scan", "row"), .column = field("scan", "column"), .frame = field("scan", "timestamp")},
           })
          .message.plot();
  REQUIRE(grid.metadata().label() == "value");
  REQUIRE(grid.grid().frame().stream().field() == "timestamp");
  REQUIRE(grid.reduction() == REDUCTION_MAX);
}

TEST_CASE("Documents Warn About Cards Sharing an Identity") {
  using namespace dokime::documents;
  const Section setup{.label = "Setup", .cards = {Summary{}}};
  const Section point{.label = "Point", .cards = {Summary{}}};
  const Document duplicated{.label = "Report", .sections = {setup, Section{.label = "Results", .sections = {point}}}};
  std::ostringstream warnings;
  auto *standard_error = std::cerr.rdbuf(warnings.rdbuf());
  const auto converted = dokime::documents::detail::document(duplicated);
  std::cerr.rdbuf(standard_error);
  REQUIRE(converted.sections_size() == 2);
  REQUIRE(warnings.str().find("\"Summary\" in Section \"Point\"") != std::string::npos);
  REQUIRE(warnings.str().find("Section \"Setup\"") != std::string::npos);
}

TEST_CASE("Layouts Preserve Widths, Spans and Nested Layouts") {
  using namespace dokime::documents;
  const auto trio =
      Layout{.widths = {1, 1, 1}, .cards = {Records{.identifier = "notes"}, Text{.label = "Log", .markdown = "Quiet."}, Traceability{}}};
  const auto voltage = TimeSeries{.label = "Voltage", .y = {field("psu", "output_voltage")}, .rows = 2};
  const auto card = Card(Layout{.widths = {2, 1}, .cards = {voltage, Summary{}, trio}, .columns = 8}).message;
  REQUIRE(card.arrangement().widths_size() == 2);
  REQUIRE(card.arrangement().widths(0) == 2);
  REQUIRE(card.layout().columns() == 8);
  REQUIRE(card.arrangement().cards(0).layout().rows() == 2);
  REQUIRE_FALSE(card.arrangement().cards(1).has_layout());
  REQUIRE(card.arrangement().cards(2).arrangement().cards_size() == 3);
}

TEST_CASE("Traces Carry Their Own Axis and Colour") {
  using namespace dokime::documents;
  const auto current = Trace{.y = field("psu", "output_current"), .axis = dokime::TRACE_AXIS_RIGHT};
  const auto heat =
      Trace{.y = field("psu", "output_voltage"), .color = field("psu", "temperature"), .color_scale = dokime::COLOR_SCALE_VIRIDIS};
  const auto card = Card(TimeSeries{.label = "Supply Rails", .y = {heat, current}, .unit = "V", .columns = 6}).message;
  REQUIRE(card.metadata().identifier() == "supply.rails");
  REQUIRE(card.layout().columns() == 6);
  REQUIRE(card.plot().kind() == dokime::PLOT_KIND_TIME_SERIES);
  REQUIRE(card.plot().traces(0).color_scale() == dokime::COLOR_SCALE_VIRIDIS);
  REQUIRE(card.plot().traces(1).color_scale() == dokime::COLOR_SCALE_UNSPECIFIED);
  REQUIRE_FALSE(card.plot().traces(1).has_color());
  REQUIRE(card.plot().traces(1).axis() == dokime::TRACE_AXIS_RIGHT);
}

TEST_CASE("Comparisons Build Filters and Keep Their Operand's Type") {
  using namespace dokime::documents;
  const auto voltage = field("psu", "voltage");
  const TimeSeries plot{.y = {voltage},
                        .filters = {voltage > 12, voltage <= 24.5, field("log", "text").contains("fault"), voltage.exists()}};
  const auto filters = Card(plot).message.plot().filters();
  REQUIRE(filters.size() == 4);
  REQUIRE(filters[0].operator_() == dokime::FILTER_OPERATOR_GT);
  REQUIRE(filters[0].value().integer() == 12);
  REQUIRE(filters[1].operator_() == dokime::FILTER_OPERATOR_LE);
  REQUIRE(filters[1].value().number() == 24.5);
  REQUIRE(filters[2].value().text() == "fault");
  REQUIRE(filters[3].operator_() == dokime::FILTER_OPERATOR_EXISTS);
  // A Comparison in an if Does Not Compile: It Selects Rows When the Host Reads Them.
  STATIC_REQUIRE_FALSE(std::is_constructible_v<bool, Filter>);
  STATIC_REQUIRE_FALSE(std::is_constructible_v<bool, Expression>);
}

TEST_CASE("Lanes Preserve Declarations and Operation Assignments", "[builders]") {
  const auto instrument = dokime::Lane::serial("instrument");
  const dokime::operations::OperationValue<double, double> operation{.identifier = "example.measure",
                                                                     .handler =
                                                                         [](dokime::operations::Context &, double value) {
                                                                           return value;
                                                                         },
                                                                     .lane = instrument};
  const dokime::Plugin plugin("example", "1.0.0", {.lanes = {instrument}, .operations = {operation}});
  const auto description = plugin.describe();
  REQUIRE(description.lanes.size() == 1);
  REQUIRE(description.lanes[0].name() == "instrument");
  REQUIRE(description.lanes[0].serial());
  const auto selected = find_if(description.operations.begin(), description.operations.end(), [](const auto &value) {
    return value.identifier == "example.measure";
  });
  REQUIRE(selected != description.operations.end());
  REQUIRE(selected->lane == "instrument");

  const dokime::Plugin missing("missing", "1.0.0", {.operations = {operation}});
  REQUIRE_THROWS_AS(missing.describe(), invalid_argument);
}

TEST_CASE("Heat Strips Preserve Bindings and Reducers") {
  using namespace dokime::documents;
  HeatStrip heat{.y = {field("scan", "value")}, .cells = field("scan", "cell"), .facet = field("scan", "facet")};
  REQUIRE(heat.reduction == dokime::REDUCTION_LAST);
  for (auto reduction : {dokime::REDUCTION_LAST, dokime::REDUCTION_MAX, dokime::REDUCTION_MEAN, dokime::REDUCTION_COUNT}) {
    heat.reduction = reduction;
    const auto decoded = Card(heat).message.plot();
    REQUIRE(decoded.kind() == dokime::PLOT_KIND_HEAT_STRIP);
    REQUIRE(decoded.reduction() == reduction);
    REQUIRE(decoded.cell().stream().field() == "cell");
    REQUIRE(decoded.facet().stream().field() == "facet");
    REQUIRE(decoded.traces_size() == 1);
  }
}
