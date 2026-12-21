# SPDX-License-Identifier: Apache-2.0

"""Plugin Records Keep One Identity Across Operation and Template Contexts."""

# === Imports === #

from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock

from google.protobuf.timestamp_pb2 import Timestamp
from harmos import plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

import dokime_sdk.templates
from dokime_sdk import Plugin, Suite
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2 import RecordsAppendResponse
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import RecordContracts
from dokime_sdk.operations import Context
from dokime_sdk.templates import Document, Record, Section, TestTemplate, TimeSeries

# === Classes === #

EVENT = Record(int, identifier="event", label="Event")


class CaptureTestTemplate(TestTemplate):
    records = (EVENT,)


class InspectTestTemplate(TestTemplate):
    pass


class CaptureSuite(Suite):
    templates = (
        CaptureTestTemplate,
        InspectTestTemplate,
    )


class EventPlugin(Plugin):
    version = "1.0.0"
    records = (EVENT,)
    suites = (CaptureSuite,)


class PluginRecordTests(IsolatedAsyncioTestCase):
    def test_documents_bind_plugin_records_without_template_record_declarations(self) -> None:
        began = Record(str, identifier="began")
        ended = Record(str, identifier="ended")
        elapsed = ended.time_since(began)

        class DurationTemplate(TestTemplate):
            execution_document = Document("Durations", sections=[Section("Events", cards=[TimeSeries(y=elapsed)])])

        class DurationSuite(Suite):
            templates = (DurationTemplate,)

        class DurationPlugin(Plugin):
            version = "1.0.0"
            suites = (DurationSuite,)
            records = (began, ended)

        owner = DurationPlugin()
        template = owner._suites[0].templates[0]
        bound = template.definition().execution_document.sections[0].cards[0].plot.traces[0].y
        self.assertEqual(bound.transform.time_between, template.resolve(began))
        self.assertEqual(bound.transform.input.record.identifier, template.resolve(ended))
        self.assertEqual(elapsed.message.transform.time_between, "began")
        self.assertEqual(elapsed.message.transform.input.record.identifier, "ended")

    def test_records_are_declared_once_at_plugin_scope(self) -> None:
        self.assertRaises(TypeError, Record, object, identifier="event")
        owner = EventPlugin()
        section = next(item for item in owner.declarations().sections if item.type == RecordContracts.DESCRIPTOR.full_name)
        records = RecordContracts.FromString(section.payload).records
        self.assertEqual([item.metadata.identifier for item in records], ["event.event"])
        for template in owner._suites[0].templates:
            self.assertEqual(template.resolve(EVENT), "event.event")

    async def test_templates_write_only_the_records_they_list(self) -> None:
        owner = EventPlugin()
        transport = plugin.Context(Request(scope="execution", attempt=1), owner.identifier, {})
        inspect = dokime_sdk.templates.Context(transport, owner, {}, owner._suites[0].templates[1])
        with self.assertRaisesRegex(ValueError, "Template's records"):
            await inspect.record(EVENT, 1)

        # The Template's Own Listing Declares the Record; the Plugin Need Not Repeat It.
        class TemplateOnlyPlugin(Plugin):
            version = "1.0.0"
            suites = (CaptureSuite,)

        declared = TemplateOnlyPlugin()
        self.assertEqual(declared._suites[0].templates[0].resolve(EVENT), "template_only.event")

    async def test_observer_record_calls_leave_recipient_selection_to_the_host(self) -> None:
        owner = EventPlugin()
        transport = plugin.Context(Request(attempt=1), owner.identifier, {})
        transport.now = AsyncMock(return_value=Timestamp(seconds=1))
        transport._call = AsyncMock(return_value=RecordsAppendResponse(ordinal=7))
        result = await Context(transport, owner).record(EVENT, 42, request_id="event")
        self.assertEqual(result, 7)
        call = transport._call.await_args
        assert call is not None
        request = call.args[1]
        self.assertEqual(request.execution, "")
        self.assertEqual(request.kind, "event.event")
        self.assertEqual(request.request_id, "event")
        self.assertEqual(request.source_at, Timestamp(seconds=1))
