# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Plugin Declares Model Rows, and Peers and Clients Read Them Back as Models."""

# === Imports === #

# Standard Library Imports
from collections.abc import AsyncIterator
from hashlib import sha256
from types import SimpleNamespace
from typing import Any, cast
from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock

# Third Party Imports
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import Request
from harmos._generated.proto.plugin.v1.subscriptions_pb2 import SubscriptionsSubscribeResponse

# Local Imports
from dokime_sdk import Client, Execution, Gap, Plugin, StreamRow
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2 import RecordsAppendResponse, RecordsListResponse
from dokime_sdk._generated.proto.host.v1.evidence.samples_pb2 import SamplesListResponse
from dokime_sdk._generated.proto.host.v1.executions.schemas_pb2 import SchemasGetResponse
from dokime_sdk._generated.proto.host.v1.executions_pb2 import ExecutionDetail, FrozenSchemas
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import RecordContracts
from dokime_sdk.operations import Context, Model
from dokime_sdk.templates import Observer, Stream, record

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class CoolantReading(Model):
    celsius: float
    loop: str


class CoolantAlarm(Model):
    loop: str
    level: int


ALARM = record(CoolantAlarm, identifier="alarm", label="Alarm")


class Coolant(Observer[CoolantReading]):
    row = CoolantReading

    async def sample(self, ctx: Context) -> CoolantReading:
        reading = CoolantReading(celsius=81.5, loop="primary")
        await ctx.record(ALARM, CoolantAlarm(loop=reading.loop, level=2))
        return reading


class CoolantPlugin(Plugin):
    version = "1.0.0"
    observers = (Coolant,)
    records = (ALARM,)


class ModelRowsStory(IsolatedAsyncioTestCase):
    async def test_model_rows_reach_peers_and_clients_as_models(self) -> None:
        # The Catalog Names Each Model's Built Message and Carries Its Descriptor.
        author = CoolantPlugin()
        declarations = author.declarations()
        contracts = next(item for item in declarations.sections if item.type == RecordContracts.DESCRIPTOR.full_name)
        self.assertEqual(RecordContracts.FromString(contracts.payload).records[0].message, "dokime.user.CoolantAlarm")
        self.assertEqual([item.row for item in declarations.streams], ["dokime.user.CoolantReading"])

        # One Observer Sample Publishes a Reading and Writes an Alarm Record.
        definition, sample, _ = author._plugin._registrations()[1][0]
        transport = plugin.Context(Request(attempt=1), author.identifier, {})
        transport.now = AsyncMock(return_value=Timestamp(seconds=1))
        transport._call = AsyncMock(return_value=RecordsAppendResponse(ordinal=1))
        await cast(Any, definition.on_start)(transport)
        reading = (await cast(Any, sample)(transport)).SerializeToString()
        alarm = cast(Any, transport._call.await_args).args[1].payload

        # A Peer Subscribed to the Readings Receives Models Between Gaps.
        async def incoming() -> AsyncIterator[SubscriptionsSubscribeResponse]:
            yield SubscriptionsSubscribeResponse(row={"payload": reading, "source": {"seconds": 1}, "received": {"seconds": 2}})
            yield SubscriptionsSubscribeResponse(missed=3)

        transport.subscribe = AsyncMock(side_effect=lambda stream, row, max_item_bytes: plugin.Subscription(cast(Any, incoming()), row))
        rows = await Context(transport, author).subscribe(Stream("coolant.coolant", CoolantReading), max_item_bytes=4096)
        expected = CoolantReading(celsius=81.5, loop="primary")
        row = StreamRow(expected, Timestamp(seconds=1), Timestamp(seconds=2))  # ty: ignore[invalid-argument-type]
        self.assertEqual([item async for item in rows], [row, Gap(3)])

        # A Client Checks the Frozen Bindings Against the Declared Models and Reads Models Back.
        frozen = FrozenSchemas(
            digest=sha256(declarations.types.SerializeToString()).digest(),
            records=[{"record_type": "coolant.alarm", "message_name": "dokime.user.CoolantAlarm"}],
            streams=[{"stream": "coolant.coolant", "message_name": "dokime.user.CoolantReading"}],
        )
        detail = ExecutionDetail(summary={"execution_id": "execution", "case_id": "case"}, cycle_id="cycle", schemas=frozen)
        scope = {"execution_id": "execution"}
        schemas = SchemasGetResponse(
            types=declarations.types, digest=frozen.digest, records=frozen.records, streams=frozen.streams, resolved_at=detail.resolved_at
        )
        records = RecordsListResponse(records=[{"record_type": "coolant.alarm", "scope": scope, "payload": alarm}])
        samples = SamplesListResponse(samples=[{"raw": {"stream": "coolant.coolant", "scope": scope, "payload": reading}}])
        host = SimpleNamespace(
            executions=SimpleNamespace(schemas=SimpleNamespace(get=AsyncMock(return_value=schemas))),
            evidence=SimpleNamespace(
                records=SimpleNamespace(list=AsyncMock(return_value=records)), samples=SimpleNamespace(list=AsyncMock(return_value=samples))
            ),
        )
        execution = Execution._bind(Client._bind(cast(Any, host)), detail)
        alarms = await execution.records("coolant.alarm", row_type=CoolantAlarm).read()
        self.assertEqual([item.value for item in alarms], [CoolantAlarm(loop="primary", level=2)])
        readings = await execution.samples("coolant.coolant", row_type=CoolantReading).collect()
        self.assertEqual([item.value for item in readings], [expected])


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
