# SPDX-License-Identifier: Apache-2.0

"""Plugin Records Keep One Identity Across Operation and Template Contexts."""

# === Imports === #

from datetime import UTC, date, datetime, timedelta
from enum import Enum
from typing import Literal
from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock

from google.protobuf.timestamp_pb2 import Timestamp
from harmos import plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request

import dokime_sdk.templates
from dokime_sdk import Plugin, Suite
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2 import RecordsAppendResponse
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import RecordContracts
from dokime_sdk.operations import Context
from dokime_sdk.templates import Document, Field, Record, Section, TestTemplate, TimeSeries, UInt64

# === Classes === #


class Event(Record):
    value: Field[int] = Field("Value", unit="ms")


class CaptureTestTemplate(TestTemplate):
    records = (Event,)


class InspectTestTemplate(TestTemplate):
    pass


class CaptureSuite(Suite):
    templates = (
        CaptureTestTemplate,
        InspectTestTemplate,
    )


class EventPlugin(Plugin):
    version = "1.0.0"
    suites = (CaptureSuite,)


class PluginRecordTests(IsolatedAsyncioTestCase):
    def test_elapsed_time_binds_both_records(self) -> None:
        class Began(Record):
            cause: Field[str] = Field("Cause")

        class Ended(Record):
            cause: Field[str] = Field("Cause")

        elapsed = Ended.time_since(Began)

        class DurationTemplate(TestTemplate):
            records = (Began, Ended)
            execution_document = Document("Durations", sections=[Section("Events", cards=[TimeSeries(y=elapsed)])])

        class DurationSuite(Suite):
            templates = (DurationTemplate,)

        class DurationPlugin(Plugin):
            version = "1.0.0"
            suites = (DurationSuite,)

        owner = DurationPlugin()
        template = owner._suites[0].templates[0]
        bound = template.definition().execution_document.sections[0].cards[0].plot.traces[0].y
        self.assertEqual(bound.transform.time_between, template.resolve(Began))
        self.assertEqual(bound.transform.input.record.identifier, template.resolve(Ended))
        self.assertEqual(elapsed.message.transform.time_between, "began")
        self.assertEqual(elapsed.message.transform.input.record.identifier, "ended")

    def test_fields_hold_named_states_times_and_large_counts_exactly(self) -> None:
        class State(Enum):
            READY = "ready"
            TRIPPED = "tripped"

        class Status(Record):
            state: Field[State] = Field("State")
            mode: Field[Literal["local", "remote"]] = Field("Mode")
            since: Field[datetime] = Field("Since")
            due: Field[date] = Field("Calibration Due")
            held: Field[timedelta] = Field("Held")
            cycles: Field[UInt64] = Field("Cycles")
            limits: Field[list[UInt64]] = Field("Limits")

        since = datetime(2026, 12, 22, 8, 30, tzinfo=UTC)
        stated = {"state": State.TRIPPED, "mode": "remote", "since": since, "due": since.date(), "held": timedelta(milliseconds=5)}
        status = Status(**stated, cycles=2**64 - 1, limits=[0, 2**64 - 1])
        self.assertEqual(Status._decode(Status._message().FromString(status._encode().SerializeToString())), status)
        self.assertRaises(ValueError, Status, **stated, cycles=-1, limits=[])
        self.assertRaises(ValueError, Status, **stated | {"mode": "automatic"}, cycles=1, limits=[])

    def test_records_carry_their_field_labels_and_units(self) -> None:
        owner = EventPlugin()
        section = next(item for item in owner.declarations().sections if item.type == RecordContracts.DESCRIPTOR.full_name)
        (record,) = RecordContracts.FromString(section.payload).records
        self.assertEqual((record.metadata.identifier, record.metadata.label), ("event.event", "Event"))
        self.assertEqual([(field.identifier, field.label, field.unit) for field in record.fields], [("value", "Value", "ms")])
        self.assertEqual(owner._suites[0].templates[0].resolve(Event), "event.event")

    async def test_templates_write_only_the_records_they_list(self) -> None:
        owner = EventPlugin()
        transport = plugin.Context(Request(scope="execution", attempt=1), owner.identifier, {})
        inspect = dokime_sdk.templates.Context(transport, owner, owner._suites[0].templates[1], TestCase())
        with self.assertRaisesRegex(ValueError, "List It.*on InspectTestTemplate"):
            await inspect.record(Event(value=1))

    async def test_observer_record_calls_leave_recipient_selection_to_the_host(self) -> None:
        owner = EventPlugin()
        transport = plugin.Context(Request(attempt=1), owner.identifier, {})
        transport.now = AsyncMock(return_value=Timestamp(seconds=1))
        transport._call = AsyncMock(return_value=RecordsAppendResponse(ordinal=7))
        result = await Context(transport, owner).record(Event(value=42))
        self.assertEqual(result, 7)
        call = transport._call.await_args
        assert call is not None
        request = call.args[1]
        self.assertEqual(request.execution, "")
        self.assertEqual(request.kind, "event.event")
        self.assertEqual(Event._decode(Event._message().FromString(request.payload)), Event(value=42))
        self.assertEqual(request.source_at, Timestamp(seconds=1))
