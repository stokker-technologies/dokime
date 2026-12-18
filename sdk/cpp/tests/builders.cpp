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
#include "dokime/parameters.hpp"
#include "dokime/plugin.hpp"
#include <algorithm>
#include <catch2/catch_test_macros.hpp>
#include <iostream>
#include <sstream>
using dokime::AGGREGATE_MEDIAN;
using dokime::ARITHMETIC_OPERATOR_SUBTRACT;
using dokime::CONTOUR_RENDER_BANDS;
using dokime::REDUCTION_MAX;
using dokime::REDUCTION_MEAN;
using std::find_if;
using std::invalid_argument;

TEST_CASE("Telemetry at Records Preserves Owned Operands and Optional Tolerance") {
  const auto input = dokime::authoring::field("readings", "value");
  const auto sampled = input.at("status");
  const auto bounded = sampled.within_s(0.5);
  dokime::DataExpression decoded;
  REQUIRE(decoded.ParseFromString(bounded.message.SerializeAsString()));
  REQUIRE_FALSE(sampled.message.transform().at().has_within_s());
  REQUIRE(decoded.transform().at().within_s() == 0.5);
  REQUIRE(decoded.transform().at().record_type() == "status");
  REQUIRE(sampled.detail("event").message.transform().detail() == "event");
  REQUIRE_THROWS_AS(input.within_s(0.5), invalid_argument);
}

TEST_CASE("Documents Preserve Composed Plot Operands") {
  using dokime::authoring::field;
  using namespace dokime::documents;
  auto input = field("scan", "temperature");
  Expression target;
  target.message.set_parameter("target");
  Expression tolerance;
  tolerance.message.set_parameter("tolerance");
  const ReferenceBand band{.center = target, .tolerance = tolerance};
  const Contour surface{
      .label = "Temperature Map",
      .id = "temperature.map",
      .x = field("scan", "position_x"),
      .y = {Trace{.y = field("scan", "position_y"), .z = input * 2 - 1}},
      .reduction = REDUCTION_MEAN,
      .render = CONTOUR_RENDER_BANDS,
      .reference_bands = {band},
  };
  const Section map{.label = "Map", .cards = {surface, Records{}}};
  const dokime::Document document = Document{.label = "Scan", .sections = {map}};
  input.message.mutable_stream()->set_field("changed");
  dokime::Document decoded;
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
  REQUIRE(captured.reference_bands(0).tolerance().parameter() == "tolerance");
  REQUIRE(decoded.sections(0).cards(1).evidence() == dokime::EVIDENCE_CARD_RECORDS);
  const dokime::Plot grid = GridChart{
      .y = {Trace{.y = field("scan", "value")}},
      .reduction = REDUCTION_MAX,
      .grid = Grid{.row = field("scan", "row"), .column = field("scan", "column"), .frame = field("scan", "timestamp")},
  };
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
  const dokime::Document converted = duplicated;
  std::cerr.rdbuf(standard_error);
  REQUIRE(converted.sections_size() == 2);
  REQUIRE(warnings.str().find("\"Summary\" in Section \"Point\"") != std::string::npos);
  REQUIRE(warnings.str().find("Section \"Setup\"") != std::string::npos);
}

TEST_CASE("Layouts Preserve Widths, Spans and Nested Layouts") {
  using dokime::authoring::field;
  using namespace dokime::documents;
  const auto trio =
      Layout{.widths = {1, 1, 1}, .cards = {Records{.id = "notes"}, Text{.label = "Log", .markdown = "Quiet."}, Traceability{}}};
  const auto voltage = TimeSeries{.label = "Voltage", .y = {Trace{.y = field("psu", "output_voltage")}}, .rows = 2};
  const dokime::Card card = Layout{.widths = {2, 1}, .cards = {voltage, Summary{}, trio}, .columns = 8};
  REQUIRE(card.arrangement().widths_size() == 2);
  REQUIRE(card.arrangement().widths(0) == 2);
  REQUIRE(card.layout().columns() == 8);
  REQUIRE(card.arrangement().cards(0).layout().rows() == 2);
  REQUIRE_FALSE(card.arrangement().cards(1).has_layout());
  REQUIRE(card.arrangement().cards(2).arrangement().cards_size() == 3);
}

TEST_CASE("Traces Carry Their Own Axis and Colour") {
  using dokime::authoring::field;
  using namespace dokime::documents;
  const auto current = Trace{.y = field("psu", "output_current"), .axis = dokime::TRACE_AXIS_RIGHT};
  const auto heat =
      Trace{.y = field("psu", "output_voltage"), .color = field("psu", "temperature"), .color_scale = dokime::COLOR_SCALE_VIRIDIS};
  const dokime::Card card = TimeSeries{.label = "Supply Rails", .y = {heat, current}, .unit = "V", .columns = 6};
  REQUIRE(card.metadata().identifier() == "supply.rails");
  REQUIRE(card.layout().columns() == 6);
  REQUIRE(card.plot().kind() == dokime::PLOT_KIND_TIME_SERIES);
  REQUIRE(card.plot().traces(0).color_scale() == dokime::COLOR_SCALE_VIRIDIS);
  REQUIRE(card.plot().traces(1).color_scale() == dokime::COLOR_SCALE_UNSPECIFIED);
  REQUIRE_FALSE(card.plot().traces(1).has_color());
  REQUIRE(card.plot().traces(1).axis() == dokime::TRACE_AXIS_RIGHT);
}

TEST_CASE("Parameters Preserve Types Expansion and Bounds") {
  using namespace dokime::authoring;
  const dokime::Parameter voltage =
      Number{.id = "voltage", .label = "Voltage", .unit = "V", .default_value = 230.0, .min = 0.0, .max = 300.0};
  const dokime::Parameter count = Count{.id = "samples", .label = "Samples", .default_value = UINT64_MAX};
  const dokime::Parameter flag = Flag{.id = "enabled", .label = "Enabled", .default_value = true};
  const dokime::Parameter sweep = Sweep{.id = "load", .label = "Load", .values = {80.0, 100.0}};
  const dokime::Parameter ladder = Numbers{.id = "steps", .label = "Steps", .values = {10.0, 20.0}, .min_items = 1, .max_items = 8};
  const dokime::Parameter open = Number{.id = "open", .label = "Open"};
  REQUIRE_FALSE(open.has_min());
  REQUIRE_FALSE(open.has_max());
  REQUIRE_FALSE(open.has_expression());
  dokime::Parameter decoded;
  REQUIRE(decoded.ParseFromString(voltage.SerializeAsString()));
  REQUIRE(decoded.expression().literal().number() == 230.0);
  REQUIRE(decoded.unit() == "V");
  REQUIRE(decoded.min() == 0.0);
  REQUIRE(decoded.max() == 300.0);
  REQUIRE(count.expression().literal().unsigned_integer() == UINT64_MAX);
  REQUIRE(flag.expression().literal().boolean());
  REQUIRE(sweep.expansion().cartesian());
  REQUIRE(sweep.expression().array().values_size() == 2);
  REQUIRE(ladder.expression().literal().list().values(1).number() == 20.0);
  REQUIRE(ladder.min_items() == 1);
  REQUIRE(ladder.max_items() == 8);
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
  using dokime::authoring::field;
  using dokime::documents::HeatStrip;
  using dokime::documents::Trace;
  HeatStrip heat{.y = {Trace{.y = field("scan", "value")}}, .cells = field("scan", "cell"), .facet = field("scan", "facet")};
  REQUIRE(heat.reduction == dokime::REDUCTION_LAST);
  for (auto reduction : {dokime::REDUCTION_LAST, dokime::REDUCTION_MAX, dokime::REDUCTION_MEAN, dokime::REDUCTION_COUNT}) {
    heat.reduction = reduction;
    const dokime::Plot message = heat;
    dokime::Plot decoded;
    REQUIRE(decoded.ParseFromString(message.SerializeAsString()));
    REQUIRE(decoded.kind() == dokime::PLOT_KIND_HEAT_STRIP);
    REQUIRE(decoded.reduction() == reduction);
    REQUIRE(decoded.cell().stream().field() == "cell");
    REQUIRE(decoded.facet().stream().field() == "facet");
    REQUIRE(decoded.traces_size() == 1);
  }
}
