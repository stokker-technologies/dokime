# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""An Author Composes A Report And Reopens Its Generated Wire Message."""

# === Imports === #

# Standard Library Imports
import unittest
from typing import Any, cast

import dokime_sdk.templates

# Third Party Imports
# Local Imports
from dokime_sdk._generated.proto.model.v1.expressions_pb2 import ArithmeticOperator
from dokime_sdk.templates import (
    Contour,
    Document,
    Field,
    Grid,
    GridAxisEntry,
    GridChart,
    GridHighlight,
    HeatStrip,
    Histogram,
    Layout,
    Record,
    Records,
    ReferenceBand,
    ReferenceLine,
    Section,
    Stream,
    Summary,
    Text,
    Tile,
    TimeSeries,
    Trace,
    Xy,
)

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Samples(Stream):
    identifier = "example.samples"
    cell: Field[float] = Field("Cell")
    column: Field[float] = Field("Column")
    facet: Field[float] = Field("Facet")
    frame: Field[float] = Field("Frame")
    row: Field[float] = Field("Row")
    temperature: Field[float] = Field("Temperature")
    value: Field[float] = Field("Value")
    x: Field[float] = Field("X")
    y: Field[float] = Field("Y")


class DocumentStory(unittest.TestCase):
    def test_arithmetic_combines_rows_with_whole_run_aggregates(self) -> None:
        voltage = dokime_sdk.templates.field("supply", "voltage")
        reading = Trace(voltage - voltage.median())
        aggregates = [voltage.count(), voltage.sum(), voltage.min(), voltage.max(), voltage.mean(), voltage.std()]
        aggregates += [voltage.median(), voltage.percentile(95), voltage.rms(), voltage.first(), voltage.last()]
        spread = (voltage - voltage.mean()) / voltage.std()
        document = Document("Supply", sections=[Section("Voltage", cards=[TimeSeries("Deviation", y=[reading])])]).message
        reopened = type(document).FromString(document.SerializeToString())
        arithmetic = reopened.sections[0].cards[0].plot.traces[0].y.arithmetic
        self.assertEqual(arithmetic.left, voltage.message)
        self.assertEqual(arithmetic.operator, ArithmeticOperator.ARITHMETIC_OPERATOR_SUBTRACT)
        self.assertEqual(arithmetic.right.aggregate.kind, int(dokime_sdk.templates.Aggregate.MEDIAN))
        self.assertEqual(len({int(a.message.aggregate.kind) for a in aggregates}), len(dokime_sdk.templates.Aggregate))
        self.assertEqual(spread.message.arithmetic.operator, ArithmeticOperator.ARITHMETIC_OPERATOR_DIVIDE)
        self.assertEqual((2 - voltage).message.arithmetic.left.literal.number, 2.0)
        self.assertEqual((voltage * 2).message.arithmetic.right.literal.number, 2.0)
        with self.assertRaises(TypeError):
            cast(Any, voltage) + "1"

    def test_telemetry_at_record_histograms_roundtrip(self) -> None:
        class LinkChange(Record):
            event: Field[str] = Field("Event")

        sampled = Samples.value.at(LinkChange)
        plots = [Histogram(y=sampled, filters=[LinkChange.event == event]) for event in ("disconnected", "connected")]
        document = Document("Tracking", sections=[Section("Connection Events", cards=plots)]).message
        reopened = type(document).FromString(document.SerializeToString())
        for card, event in zip(reopened.sections[0].cards, ("disconnected", "connected"), strict=True):
            self.assertEqual(card.plot.traces[0].y.transform.at.record_type, "link_change")
            self.assertEqual(card.plot.filters[0].expression, LinkChange.event.message)
            self.assertEqual(card.plot.filters[0].value.text, event)

    def test_layouts_roundtrip_their_widths_spans_and_nesting(self) -> None:
        voltage = TimeSeries("Voltage", y=dokime_sdk.templates.field("readings", "value"), rows=2)
        summary = Summary(tiles=[Tile("Last", dokime_sdk.templates.field("readings", "value"))])
        trio = Layout(widths=[1, 1, 1], cards=[Records(), Records("Notes", identifier="notes"), Records("Log", identifier="log")])
        supply = Layout(widths=[2, 1], cards=[voltage, summary, trio], columns=8)
        document = Document("Report", sections=[Section("Supply", cards=[supply])]).message
        reopened = type(document).FromString(document.SerializeToString())
        layout = reopened.sections[0].cards[0]
        self.assertEqual(list(layout.arrangement.widths), [2, 1])
        self.assertEqual(layout.layout.columns, 8)
        self.assertEqual(layout.arrangement.cards[0].layout.rows, 2)
        self.assertFalse(layout.arrangement.cards[1].HasField("layout"))
        self.assertEqual(list(layout.arrangement.cards[2].arrangement.widths), [1, 1, 1])
        self.assertEqual(len(layout.arrangement.cards[2].arrangement.cards), 3)

    def test_collapsed_sections_roundtrip(self) -> None:
        document = Document("Report", sections=[Section("Open"), Section("Closed", collapsed=True)]).message
        reopened = type(document).FromString(document.SerializeToString())
        self.assertEqual([section.collapsed for section in reopened.sections], [False, True])

    def test_heat_strip_document_roundtrips_every_reducer(self) -> None:
        for reduction in (
            dokime_sdk.templates.Reduction.LAST,
            dokime_sdk.templates.Reduction.MAX,
            dokime_sdk.templates.Reduction.MEAN,
            dokime_sdk.templates.Reduction.COUNT,
        ):
            plot = HeatStrip(
                "Heat Strip",
                y=Samples.value,
                cells=Samples.cell,
                facet=Samples.facet,
                reduction=reduction,
            )
            document = Document("Report", sections=[Section("Values", cards=[plot])]).message
            decoded = type(document).FromString(document.SerializeToString())
            self.assertEqual(decoded, document)
            captured = decoded.sections[0].cards[0].plot
            self.assertEqual(captured.cell.stream.field, "cell")
            self.assertEqual(captured.facet.stream.field, "facet")
            self.assertEqual(captured.reduction, int(reduction))

    def test_contour_render_requires_cells_or_bands(self) -> None:
        for render in (3, 4):
            with self.assertRaisesRegex(TypeError, "CELLS or ContourRender.BANDS"):
                Contour(render=cast(Any, render))

    def test_compose_serialize_and_reopen(self) -> None:
        # Build A Contour And Playback Grid From A Declared Stream.
        reading = Samples.temperature * 2.0
        contour = Contour(
            "Temperature",
            x=Samples.x,
            y=Trace(Samples.y, z=reading),
            reduction=dokime_sdk.templates.Reduction.MEAN,
            render=dokime_sdk.templates.ContourRender.BANDS,
            reference_lines=[ReferenceLine(reading.median(), label="Median")],
            reference_bands=[ReferenceBand(center=3.3, tolerance=0.1, label="Supply")],
        )
        playback = Grid(
            row=Samples.row,
            column=Samples.column,
            frame=Samples.frame,
            rows=[GridAxisEntry(key="sensor", label="Sensor")],
            columns=[GridAxisEntry(key="site", label="Site")],
            highlights=[GridHighlight(row=Samples.row, column=Samples.column, label="Hot")],
        )
        grid = GridChart(
            y=Samples.value,
            grid=playback,
        )
        summary = Summary(tiles=[Tile("Maximum", reading.max())])
        document = Document("Evidence", sections=[Section("Measurements", cards=[contour, grid, summary])])

        # Reopen The Same Wire Format The Host Consumes.
        reopened = type(document.message).FromString(document.message.SerializeToString())
        surface, playback, summary = reopened.sections[0].cards
        (trace,) = surface.plot.traces
        self.assertEqual(trace.z.arithmetic.left.stream.identifier, "example.samples")
        self.assertEqual(trace.z.arithmetic.right.literal.number, 2.0)
        self.assertEqual(trace.y.stream.field, "y")
        self.assertEqual(playback.plot.grid.frame.stream.field, "frame")
        self.assertEqual(playback.plot.grid.rows[0].label, "Sensor")
        self.assertEqual(playback.plot.grid.highlights[0].row.stream.field, "row")
        self.assertEqual(surface.plot.reference_lines[0].value, reading.median().message)
        self.assertEqual(surface.plot.reference_bands[0].tolerance.literal.number, 0.1)
        self.assertEqual(summary.summary.tiles[0].value.aggregate.input, reading.message)
        self.assertFalse(reading.message.HasField("aggregate"))

        self.assertRaises(TypeError, Xy, y=reading, reduction=cast(Any, "mean"))
        self.assertRaises(TypeError, Xy, y=["reading"])
        self.assertRaises(TypeError, ReferenceLine, "3.3")
        self.assertRaises(TypeError, cast(Any, dokime_sdk.templates.TimeSeries), y=reading, hole=0.5)

    def test_plot_cards_roundtrip(self) -> None:
        line = TimeSeries("Voltage", identifier="voltage", unit="V", columns=6, y=dokime_sdk.templates.field("samples", "voltage"))
        section = Section("Values", cards=[line, Records(identifier="records")])
        line.message.traces.clear()
        card, records = section.message.cards
        self.assertEqual((card.metadata.identifier, len(card.plot.traces), card.layout.columns), ("voltage", 1, 6))
        self.assertEqual((records.metadata.identifier, records.WhichOneof("body")), ("records", "evidence"))

    def test_values_compare_print_and_refuse_a_lone_part(self) -> None:
        def section(unit: str) -> Section:
            return Section("Values", cards=[TimeSeries("Voltage", y=[Samples.value], unit=unit), Text("Note", "Stable", columns=6)])

        self.assertEqual(section("V"), section("V"))
        self.assertNotEqual(section("V"), section("mV"))
        self.assertNotEqual(Text("Note", "Stable"), Text("Note", "Stable", columns=6))
        self.assertEqual(
            repr(section("V")),
            "Section('Values', cards=(TimeSeries('Voltage', y=(Expression(example.samples.value),), unit='V'), Text('Note', 'Stable', columns=6)))",
        )
        plot: Any = TimeSeries("Voltage", y=Samples.value)
        for build, reason in (
            (lambda: Section("Values", cards=plot), "Build Section: Pass a List of Cards"),
            (lambda: Document("Report", sections=cast(Any, section("V"))), "Build Document: Pass a List of Sections"),
            (lambda: Summary(tiles=cast(Any, Tile("Peak", Samples.value.max()))), "Build Summary: Pass a List of Tiles"),
            (lambda: Section("Values", cards=[cast(Any, section("V"))]), "List Plot or Card Values in cards"),
        ):
            self.assertRaisesRegex(TypeError, reason, build)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
