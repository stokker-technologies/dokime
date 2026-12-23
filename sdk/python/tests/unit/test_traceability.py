# SPDX-License-Identifier: Apache-2.0

"""Plugin Defaults and Template Writes Share Traceability Entries."""

# === Imports === #

# Standard Library Imports
from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock

# Third Party Imports
from harmos import VISIBILITY_PROTECTED, plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

# Local Imports
import dokime_sdk.templates
from dokime_sdk import Plugin, Suite, TraceabilityEntry
from dokime_sdk._generated.proto.host.v1.evidence.traceability_pb2 import TraceabilityGetResponse, TraceabilitySetResponse
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._generated.proto.model.v1.traceability_pb2 import TraceabilityContribution
from dokime_sdk._generated.proto.plugin.v1.traceability_pb2 import TraceabilityReadRequest, TraceabilityReadResponse
from dokime_sdk.operations import Context
from dokime_sdk.templates import TestTemplate

# === Classes === #


class MeasureTestTemplate(TestTemplate):
    pass


class MeasureSuite(Suite):
    templates = (MeasureTestTemplate,)


class MeasurePlugin(Plugin):
    version = "1.0.0"
    suites = (MeasureSuite,)


class TraceabilityTests(IsolatedAsyncioTestCase):
    async def test_override_declares_a_protected_reader_and_encodes_local_entries(self) -> None:
        class BenchPlugin(MeasurePlugin):
            async def traceability(self, ctx: Context) -> list[TraceabilityEntry]:
                return [
                    TraceabilityEntry("Station", ctx.plugin.identifier, identifier="station"),
                    TraceabilityEntry("Supply", 3.3, identifier="voltage", unit="V", section="Power"),
                ]

        owner = BenchPlugin()
        declarations = owner.declarations()
        section = next(item for item in declarations.sections if item.type == TraceabilityContribution.DESCRIPTOR.full_name)
        read = TraceabilityContribution.FromString(section.payload).read
        self.assertEqual(read, "bench.traceability.read")
        operation = next(item for item in declarations.operations if item.id == read)
        self.assertEqual(operation.visibility, VISIBILITY_PROTECTED)
        self.assertEqual(operation.request, TraceabilityReadRequest.DESCRIPTOR.full_name)
        self.assertEqual(operation.response, TraceabilityReadResponse.DESCRIPTOR.full_name)

        handler = next(handler for definition, handler in owner._plugin._operations if definition.id == read)
        transport = plugin.Context(Request(attempt=1), owner.identifier, {})
        response = await handler(transport, TraceabilityReadRequest())
        self.assertEqual(
            response,
            TraceabilityReadResponse(
                entries=[
                    {"metadata": {"identifier": "station", "label": "Station"}, "value": {"text": "bench"}},
                    {"metadata": {"identifier": "voltage", "label": "Supply"}, "value": {"number": 3.3}, "unit": "V", "section": "Power"},
                ]
            ),
        )

    def test_no_override_declares_neither_section_nor_reader(self) -> None:
        declarations = MeasurePlugin().declarations()
        self.assertNotIn(TraceabilityContribution.DESCRIPTOR.full_name, {item.type for item in declarations.sections})
        self.assertNotIn("measure.traceability.read", {item.id for item in declarations.operations})

    async def test_template_sends_section_to_host(self) -> None:
        owner = MeasurePlugin()
        transport = plugin.Context(Request(scope="execution", attempt=1), owner.identifier, {})
        transport._call = AsyncMock(side_effect=[TraceabilityGetResponse(revision=b"one"), TraceabilitySetResponse()])
        context = dokime_sdk.templates.Context(transport, owner, owner._suites[0].templates[0], TestCase())
        await context.traceability(TraceabilityEntry("Serial", "123", identifier="serial", source="reader", section="Instrument"))
        call = transport._call.await_args
        assert call is not None
        request = call.args[1]
        self.assertEqual(request.value.section, "Instrument")
        self.assertEqual(request.value.source, "reader")
        self.assertEqual(request.expected_revision, b"one")
