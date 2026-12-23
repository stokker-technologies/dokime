# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Declaration Binding and Plain Payload Authoring Contracts."""

# === Imports === #

# Standard Library Imports
import json
import unittest
from datetime import timedelta
from pathlib import Path
from unittest.mock import Mock, patch

# Third Party Imports
from google.protobuf.struct_pb2 import Struct

import dokime_sdk.operations
import dokime_sdk.templates

# Local Imports
from dokime_sdk import Lane, Plugin, Scalar, Suite
from dokime_sdk._generated.proto.model.v1.metadata_pb2 import Metadata
from dokime_sdk._generated.proto.model.v1.plots_pb2 import PLOT_KIND_HEAT_STRIP, REDUCTION_LAST
from dokime_sdk.operations import Model, OperationPolicy, Request, RetryPolicy, Visibility, operation
from dokime_sdk.templates import (
    Document,
    Materialization,
    Observer,
    Parameter,
    Parameters,
    Record,
    Section,
    Stream,
    TestTemplate,
    criterion,
    materialize,
    prompt,
    step,
)

# Type Checking Imports

# === Public Exports === #

# === Constants === #

CONFIRMATION = Record(bool, label="Confirmation", identifier="confirmation")

# === Types === #

# === Classes === #


class Voltage(Model):
    volts: float


class Measure(Request[Voltage]):
    channel: int


class Read(Request[Voltage]):
    channel: int


class Hold(Request[None]):
    pass


class ConfirmationTestTemplate(TestTemplate):
    records = (CONFIRMATION,)

    @step("Confirm")
    async def confirm(self, ctx: dokime_sdk.templates.Context) -> None:
        pass

    @criterion("Confirmed")
    async def confirmed(self, ctx: dokime_sdk.templates.Context) -> bool:
        return True


class CaptureSuite(Suite):
    templates = [ConfirmationTestTemplate]


class ExamplePlugin(Plugin):
    version = "0.1.5"
    suites = [CaptureSuite]
    records = (CONFIRMATION,)


class AuthoringStory(unittest.TestCase):
    def test_documents_warn_about_cards_sharing_an_identity(self) -> None:
        templates = dokime_sdk.templates
        setup = Section("Setup", cards=[templates.Summary()])
        Document("Report", sections=[setup, Section("Results", cards=[templates.Summary("Results")])])
        point = Section("Point", cards=[templates.Text("Notes", ""), templates.Summary()])
        with self.assertWarnsRegex(UserWarning, 'Card "Summary" in Section "Point".*Section "Setup" Already Uses "summary"'):
            Document("Report", sections=[setup, Section("Results", sections=[point])])

    def test_at_builders_and_record_binding(self) -> None:
        templates = dokime_sdk.templates
        sampled = templates.field("readings", "value").label("Distance").at("reading")
        bounded = sampled.within_s(0.5)
        self.assertFalse(sampled.message.transform.at.HasField("within_s"))
        self.assertEqual(bounded.message.transform.at.within_s, 0.5)
        self.assertEqual(bounded.message.label, "Distance")
        self.assertRaises(ValueError, templates.field("readings", "value").within_s, 0.5)
        plot = templates.Histogram(
            y=sampled, filters=[templates.Filter(sampled.detail("event"), templates.FilterOperator.EQ, "disconnected")]
        )
        document = Document("Tracking", sections=[Section("Events", cards=[plot])])
        reading = Record(str, identifier="reading")

        class ReadingsTestTemplate(TestTemplate):
            execution_document = document

        class ReadingsSuite(Suite):
            templates = (ReadingsTestTemplate,)

        class ReadingsPlugin(Plugin):
            version = "1.0.0"
            suites = (ReadingsSuite,)
            records = (reading,)

        bound = ReadingsPlugin()._suites[0].templates[0].definition().execution_document.sections[0].cards[0].plot
        self.assertEqual(bound.traces[0].y.transform.at.record_type, "readings.reading")
        self.assertEqual(bound.filters[0].expression.transform.input.transform.at.record_type, bound.traces[0].y.transform.at.record_type)
        self.assertEqual(sampled.message.transform.at.record_type, "reading")

    def test_plugin_root_qualifies_explicit_and_derived_members_once(self) -> None:
        @operation("measure")
        async def measure(ctx: dokime_sdk.operations.Context, request: Measure) -> Voltage:
            return Voltage(volts=request.channel)

        @operation("example.read")
        async def read(ctx: dokime_sdk.operations.Context, request: Read) -> Voltage:
            return Voltage(volts=request.channel)

        class TrackingTestTemplateStatus(Observer[int]):
            identifier = "example.status"
            label = "Status"
            row = int

            async def sample(self, ctx: dokime_sdk.operations.Context) -> int:
                return 1

        reading = Record(int, identifier="example.reading")

        class TrackingTestTemplate(TestTemplate):
            streams = (TrackingTestTemplateStatus,)
            records = (reading,)
            identifier = "example.layout.tracking"
            question = prompt("Continue?", identifier="example.question")
            execution_document = Document("Report", id="example.report")

            @step("Read", identifier="example.take")
            async def take(self, ctx: dokime_sdk.templates.Context) -> None:
                pass

            @materialize
            def materialize(self, case: Materialization, parameters: Parameters) -> None:
                case.step("Read", self.take, identifier="example.channel")

        class LayoutSuite(Suite):
            identifier = "example.layout"
            templates = (TrackingTestTemplate,)

        class QualifiedPluginSystem(Observer[int]):
            identifier = "example.system"
            label = "System"
            row = int

            async def sample(self, ctx: dokime_sdk.operations.Context) -> int:
                return 1

        class QualifiedPlugin(Plugin):
            identifier = "example"
            version = "1.0.0"
            suites = (LayoutSuite,)
            operations = (measure, read)
            # The Template Declares Its Record and Observer; the Plugin Lists Only the Observer No Template Uses.
            observers = (QualifiedPluginSystem,)

        plugin = QualifiedPlugin()
        template = plugin._suites[0].templates[0]
        self.assertEqual(plugin._suites[0].identifier, "example.layout")
        self.assertEqual(template.identifier, "example.layout.tracking")
        self.assertEqual(template.resolve(reading), "example.reading")
        self.assertEqual(template.resolve(TrackingTestTemplate.question), "example.question")
        self.assertEqual(template.resolve(TrackingTestTemplate.take), "example.take")
        self.assertEqual(template.resolve(TrackingTestTemplateStatus), "example.status")
        self.assertEqual(template.definition().execution_document.metadata.identifier, "example.report")
        self.assertEqual(template.build({}).message.steps[0].metadata.identifier, "example.channel")
        declarations = plugin.declarations()
        self.assertEqual({item.id for item in declarations.streams}, {"example.status", "example.system"})
        registered = {item.id for item in declarations.operations}
        self.assertTrue({"example.measure", "example.read", "example.take", "example.layout.tracking.materialize"} <= registered)
        self.assertTrue(all(identifier.startswith("example.") for identifier in registered))
        required = {item.id for item in declarations.requires}
        self.assertTrue({"measure", "example.read"}.isdisjoint(required))

    def test_lanes_preserve_declarations_and_operation_assignments(self) -> None:
        instrument = Lane("instrument", serial=True)

        @operation("example.measure", lane=instrument)
        async def measure(ctx: dokime_sdk.operations.Context, request: Hold) -> None:
            pass

        class LanePlugin(Plugin):
            version = "1.0.0"
            lanes = [instrument]
            operations = [measure]

        declarations = LanePlugin().declarations()
        self.assertEqual(len(declarations.lanes), 1)
        self.assertEqual(declarations.lanes[0].name, "instrument")
        self.assertTrue(declarations.lanes[0].serial)
        selected = next(item for item in declarations.operations if item.id == "lane.example.measure")
        self.assertEqual(selected.lane, "instrument")

        class MissingLanePlugin(Plugin):
            version = "1.0.0"
            operations = [measure]

        self.assertRaises(ValueError, MissingLanePlugin)

    def test_plugin_metadata_is_contributed_and_a_label_is_required(self) -> None:
        class ObcPlugin(Plugin):
            version = "1.0.0"
            description = "Drives the on-board computer."
            tags = ("bench",)
            attributes = {"bus": "can"}

        section = next(item for item in ObcPlugin().declarations().sections if item.type == "dokime.model.v1.Metadata")
        metadata = Metadata.FromString(section.payload)
        self.assertEqual((metadata.identifier, metadata.label), ("obc", "Obc"))
        self.assertEqual(metadata.description, "Drives the on-board computer.")
        self.assertEqual(list(metadata.tags), ["bench"])
        self.assertEqual(metadata.attributes["bus"].text, "can")

        class UnlabelledPlugin(Plugin):
            version = "1.0.0"
            label = " "

        self.assertRaises(ValueError, UnlabelledPlugin)

    def test_plugin_version_uses_owning_editable_metadata_or_explicit_override(self) -> None:
        class InstalledPlugin(Plugin):
            pass

        owning = Mock()
        owning.version = "2.3.4"
        owning.read_text.return_value = json.dumps({"url": Path(__file__).resolve().parent.as_uri(), "dir_info": {"editable": True}})
        unrelated = Mock()
        unrelated.version = "9.9.9"
        unrelated.read_text.return_value = json.dumps(
            {"url": (Path(__file__).resolve().parent / "unrelated").as_uri(), "dir_info": {"editable": True}}
        )
        packages = patch("dokime_sdk._plugin.packages_distributions", return_value={})
        packages.start()
        self.addCleanup(packages.stop)
        distributions = patch("dokime_sdk._plugin.distributions", return_value=[unrelated, owning])
        installed = distributions.start()
        self.addCleanup(distributions.stop)
        self.assertEqual(InstalledPlugin()._version, "2.3.4")
        parent = Mock()
        parent.version = "0.1.0"
        parent.read_text.return_value = json.dumps({"url": Path(__file__).resolve().parents[2].as_uri(), "dir_info": {"editable": True}})
        installed.return_value = [parent, unrelated, owning]
        self.assertEqual(InstalledPlugin()._version, "2.3.4")
        installed.return_value = [unrelated]
        self.assertRaises(ValueError, InstalledPlugin)
        installed.return_value = [owning, owning]
        self.assertRaises(ValueError, InstalledPlugin)
        InstalledPlugin.version = "5.6.7"
        self.assertEqual(InstalledPlugin()._version, "5.6.7")

    def test_classes_bind_members_without_mutating_declarations(self) -> None:
        plugin = ExamplePlugin()
        template = plugin._suites[0].templates[0]
        self.assertEqual(plugin.identifier, "example")
        self.assertEqual(template.identifier, "example.capture.confirmation")
        self.assertEqual(template.resolve(CONFIRMATION), "example.confirmation")
        self.assertEqual(template.resolve(ConfirmationTestTemplate().confirm), "example.capture.confirmation.confirm")
        self.assertIsNone(ConfirmationTestTemplate.identifier)
        self.assertEqual(CONFIRMATION.identifier, "confirmation")

        class OtherSuite(Suite):
            templates = [ConfirmationTestTemplate]

        class OtherPlugin(ExamplePlugin):
            suites = [OtherSuite]
            records = (CONFIRMATION,)

        other = OtherPlugin()._suites[0].templates[0]
        self.assertEqual(other.resolve(CONFIRMATION), "other.confirmation")
        self.assertEqual(template.identifier, "example.capture.confirmation")
        self.assertRaises(ValueError, other.resolve, "other.confirmation")

    def test_acronyms_suffixes_and_local_overrides(self) -> None:
        reading = Record(int, identifier="rms")

        class ReadHTTPVoltageTestTemplate(TestTemplate):
            label = "Explicit Label"

            @step("Read", identifier="take")
            async def measure(self, ctx: dokime_sdk.templates.Context) -> None:
                pass

        class HTTPAccuracySuite(Suite):
            templates = [ReadHTTPVoltageTestTemplate]

        class HTTPPlugin(ExamplePlugin):
            suites = [HTTPAccuracySuite]
            records = (reading,)

        plugin = HTTPPlugin()
        bound = plugin._suites[0]
        template = bound.templates[0]
        self.assertEqual(plugin.identifier, "http")
        self.assertEqual(bound.identifier, "http.http_accuracy")
        self.assertEqual(bound.label, "HTTP Accuracy")
        self.assertEqual(template.identifier, "http.http_accuracy.read_http_voltage")
        self.assertEqual(template.resolve(reading), "http.rms")
        self.assertEqual(template.resolve(ReadHTTPVoltageTestTemplate.measure), "http.http_accuracy.read_http_voltage.take")

    def test_duplicate_empty_invalid_and_reused_members_fail(self) -> None:
        for identity in ("", "already..qualified", "Uppercase", "has space"):
            declaration = type("InvalidSuite", (CaptureSuite,), {"identifier": identity})
            plugin = type("InvalidPlugin", (ExamplePlugin,), {"suites": [declaration]})
            self.assertRaises(ValueError, plugin)

        class DuplicatePlugin(ExamplePlugin):
            suites = [CaptureSuite, CaptureSuite]
            records = (CONFIRMATION, CONFIRMATION)

        self.assertRaises(ValueError, DuplicatePlugin)

    def test_templates_refuse_declarations_outside_their_slots(self) -> None:
        class Reading(Observer[int]):
            pass

        for member, slot in (
            (Parameter.flag("Bare"), "Parameters Class"),
            (Record(int, identifier="bare"), "records"),
            (Stream("peer.bare"), "streams"),
            (Reading, "streams"),
        ):
            template = type("BareTestTemplate", (TestTemplate,), {"bare": member})
            suite = type("BareSuite", (Suite,), {"templates": (template,)})
            self.assertRaisesRegex(ValueError, f"Template's {slot}", type("BarePlugin", (ExamplePlugin,), {"suites": (suite,)}))

    def test_materialization_uses_a_pure_instance_and_immutable_inputs(self) -> None:
        class ChannelsParameters(Parameters):
            channels = Parameter.list("Channels", int)

        class ChannelsTestTemplate(TestTemplate):
            parameters = ChannelsParameters

            @step("Read")
            async def read(self, ctx: dokime_sdk.templates.Context, *, channel: int) -> None:
                pass

            @materialize
            def channels(self, case: Materialization, parameters: ChannelsParameters) -> None:
                for channel in parameters.channels:
                    case.step("Read", self.read, identifier=f"read_{channel}", channel=channel)

        class ChannelsSuite(Suite):
            templates = [ChannelsTestTemplate]

        class ChannelsPlugin(ExamplePlugin):
            suites = [ChannelsSuite]

        template = ChannelsPlugin()._suites[0].templates[0]
        parameters: dict[str, Scalar] = {"channels": [1, 2]}
        case = template.build(parameters)
        parameters["channels"] = []
        self.assertEqual(case.parameters["channels"], [1, 2])
        self.assertEqual(
            [item.metadata.identifier for item in case.message.steps],
            ["channels.channels.channels.read_1", "channels.channels.channels.read_2"],
        )
        self.assertEqual(
            {identifier: arguments for (_, identifier), (_, arguments) in case.bindings.items()},
            {"channels.channels.channels.read_1": {"channel": 1}, "channels.channels.channels.read_2": {"channel": 2}},
        )
        self.assertRaises(ValueError, case.step, "Duplicate", ChannelsTestTemplate.read, identifier="read_1")

    def test_operations_take_request_models_and_refuse_other_payloads(self) -> None:
        # The Request Model Names Its Reply, and Both Declare Under the Dokime Package.
        @operation(visibility=Visibility.PUBLIC)
        async def readVoltage(ctx: dokime_sdk.operations.Context, request: Measure) -> Voltage:
            return Voltage(volts=request.channel)

        class TypedPlugin(ExamplePlugin):
            operations = [readVoltage]

        declaration = next(item for item in TypedPlugin().declarations().operations if item.id == "typed.read_voltage")
        self.assertEqual((declaration.request, declaration.response), ("dokime.user.Measure", "dokime.user.Voltage"))

        # Scalars, Protobuf Messages and Plain Models Are Not Requests, and Handlers Return Exactly the Declared Reply.
        async def handler(ctx: dokime_sdk.operations.Context, request: object) -> object:
            return None

        for request, reply, action in (
            (
                int,
                int,
                r"Annotate request With a Request\[Reply\] Model Instead of int; Declare One as class Measure\(Request\[Voltage\]\)",
            ),
            (Struct, Struct, r"Annotate request With a Request\[Reply\] Model Instead of Struct; .+"),
            (Voltage, Voltage, r"Annotate request With a Request\[Reply\] Model Instead of Voltage; .+"),
            (Measure | None, Voltage, r"Annotate request With a Request\[Reply\] Model Instead of .*Measure \| None; .+"),
            (Measure, None, "Return Voltage, the Reply of Measure, Instead of NoneType"),
            (Hold, Voltage, "Return None, the Reply of Hold, Instead of Voltage"),
        ):
            handler.__annotations__ = {"ctx": dokime_sdk.operations.Context, "request": request, "return": reply}
            self.assertRaisesRegex(TypeError, f"^Declare Operation handler: {action}$", operation(), handler)

    def test_step_and_criterion_policies_reach_their_operations_unchanged(self) -> None:
        policy = OperationPolicy(retries=RetryPolicy(2, timedelta(milliseconds=100)))

        class RetriedTestTemplate(TestTemplate):
            @step("Measure", policy=policy, replay_safe=True)
            async def measure(self, ctx: dokime_sdk.templates.Context) -> None:
                pass

            @criterion("Evaluate", policy=policy)
            async def evaluate(self, ctx: dokime_sdk.templates.Context) -> bool:
                return True

        class RetriedSuite(Suite):
            templates = [RetriedTestTemplate]

        class RetriedPlugin(ExamplePlugin):
            suites = [RetriedSuite]

        operations = {item.id.rsplit(".", 1)[-1]: item for item in RetriedPlugin().declarations().operations}
        self.assertEqual(operations["measure"].policy, policy._definition())
        self.assertEqual(operations["evaluate"].policy, policy._definition())
        self.assertTrue(operations["measure"].replay_safe)
        self.assertFalse(operations["evaluate"].replay_safe)

    def test_document_declarations_bind_copies_in_each_template_home(self) -> None:
        class Temperature(Observer[float]):
            label = "Temperature"

            def sample(self, ctx: dokime_sdk.operations.Context) -> float:
                return 20.0

        plot = dokime_sdk.templates.TimeSeries("Temperature", y=Temperature.field())
        report = Document("Report", sections=[Section("Measurements", cards=[plot])])

        class ReportTestTemplate(TestTemplate):
            streams = (Temperature,)
            execution_document = report
            cycle_document = report

        class FirstSuite(Suite):
            templates = [ReportTestTemplate]

        class SecondSuite(FirstSuite):
            pass

        class ReportPlugin(ExamplePlugin):
            suites = [FirstSuite, SecondSuite]

        plugin = ReportPlugin()
        first, second = [suite.templates[0] for suite in plugin._suites]
        self.assertEqual(first.resolve(report), "report.first.report.report")
        self.assertEqual(second.resolve(report), "report.second.report.report")
        definition = first.definition()
        self.assertEqual(definition.execution_document, definition.cycle_document)
        section = definition.execution_document.sections[0]
        self.assertEqual(section.metadata.identifier, "measurements")
        self.assertEqual(section.cards[0].metadata.identifier, "temperature")
        self.assertEqual(section.cards[0].plot.traces[0].y.stream.identifier, "report.temperature")
        assert first.execution_document is not None
        first_section = first.execution_document.message.sections[0]
        declared_section = report.message.sections[0]
        first_section.metadata.identifier = "changed"
        self.assertNotEqual(first_section.metadata.identifier, declared_section.metadata.identifier)
        self.assertEqual(second.definition().execution_document.sections[0], section)
        self.assertEqual(declared_section.cards[0].plot.traces[0].y.stream.identifier, "temperature")
        self.assertEqual(report.message.metadata.identifier, "report")
        self.assertRaises(ValueError, first.resolve, Document("Unknown"))
        self.assertEqual(first.definition().cycle_document.sections[0].metadata.identifier, "measurements")


class HeatStripTests(unittest.TestCase):
    def test_heat_strip_authoring_preserves_defaults_and_operands(self) -> None:
        samples = dokime_sdk.templates.Stream("example.samples")
        templates = dokime_sdk.templates
        value = templates.Trace(samples.field("value"))
        plot = templates.HeatStrip(y=[value], cells=samples.field("cell"), facet=samples.field("facet"))
        self.assertEqual(plot.message.kind, PLOT_KIND_HEAT_STRIP)
        self.assertEqual(plot.message.reduction, REDUCTION_LAST)
        self.assertEqual(plot.message.cell.stream.field, "cell")
        self.assertEqual(plot.message.facet.stream.field, "facet")
        self.assertRaises(TypeError, templates.HeatStrip, y=[value], cells="cell")
        self.assertRaises(TypeError, templates.HeatStrip, y=[value], reduction="mean")
        self.assertRaises(TypeError, templates.HeatStrip, y=[value], reduction=4)
        self.assertRaises(TypeError, templates.Plot, y=[value])

    def test_color_scale_applies_without_a_color_expression(self) -> None:
        templates = dokime_sdk.templates
        samples = templates.Stream("example.samples")
        value = templates.Trace(samples.field("y"), z=samples.field("z"), color_scale=templates.ColorScale.VIRIDIS)
        self.assertEqual(value.message.color_scale, templates.ColorScale.VIRIDIS)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
