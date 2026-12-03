# ***
#
# dokime-rust-workspace
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Frozen and Followed Client Evidence Queries"""

# === Imports === #

# Standard Library Imports
import unittest
from collections.abc import AsyncIterator
from hashlib import sha256
from unittest.mock import patch

# Third Party Imports
from google.protobuf import descriptor_pool, message_factory
from google.protobuf.descriptor_pb2 import FileDescriptorProto, FileDescriptorSet
from google.protobuf.wrappers_pb2 import BoolValue, UInt64Value
from grpc import StatusCode
from grpc.aio import ServicerContext, server
from harmos import CLASSIFICATION_TRANSIENT

# Local Imports
from dokime_sdk._connection import connect
from dokime_sdk._generated.proto.host.v1 import executions_pb2
from dokime_sdk._generated.proto.host.v1.evidence import records_pb2, samples_pb2
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2_grpc import RecordsServicer, add_RecordsServicer_to_server
from dokime_sdk._generated.proto.host.v1.evidence.samples_pb2_grpc import SamplesServicer, add_SamplesServicer_to_server
from dokime_sdk._generated.proto.host.v1.executions import schemas_pb2
from dokime_sdk._generated.proto.host.v1.executions.schemas_pb2_grpc import SchemasServicer, add_SchemasServicer_to_server
from dokime_sdk._generated.proto.host.v1.executions_pb2_grpc import ExecutionsServicer, add_ExecutionsServicer_to_server
from dokime_sdk._transport import _BACKOFF_FIRST_S
from dokime_sdk.operations import OperationError

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class ClientEvidenceStory(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.trace: list[str] = []
        self.tokens: list[tuple[str, bytes]] = []
        self.changed_cut = False
        self.drops: list[str] = []
        self.unreachable = False
        self.failure = StatusCode.UNAVAILABLE
        self.clock = 0.0
        owner = self
        types = FileDescriptorSet()
        BoolValue.DESCRIPTOR.file.CopyToProto(types.file.add())
        # Native Descriptors Omit Synthesized JSON Names.
        for message in types.file[0].message_type:
            for field in message.field:
                field.ClearField("json_name")
        digest = sha256(types.SerializeToString()).digest()
        binding = executions_pb2.FrozenSchemas(
            digest=digest,
            records=[{"record_type": "flag", "message_name": BoolValue.DESCRIPTOR.full_name}],
            streams=[{"stream": "counter", "message_name": UInt64Value.DESCRIPTOR.full_name}],
        )

        def captured(index: int) -> records_pb2.CapturedRecord:
            return records_pb2.CapturedRecord(
                record_id=f"record-{index}",
                sequence=index,
                record_type="flag",
                schema_version=1,
                timestamp={"seconds": 1, "nanos": index},
                received_at={"seconds": 2, "nanos": index},
                source="source",
                scope={"execution_id": "execution"},
                payload=BoolValue(value=index == 2).SerializeToString(),
            )

        class Executions(ExecutionsServicer):
            async def Get(
                self, request: executions_pb2.ExecutionsGetRequest, context: ServicerContext
            ) -> executions_pb2.ExecutionsGetResponse:
                if owner.dropped("Get"):
                    await context.abort(owner.failure, "Get Execution: The Call Failed")
                owner.trace.append("Get")
                # A Followed Execution Closes Once Its Third Watch Pass Has Opened.
                closed = owner.trace.count("Watch") >= 3
                state = executions_pb2.EXECUTION_STATE_CLOSED if closed else executions_pb2.EXECUTION_STATE_OPEN
                return executions_pb2.ExecutionsGetResponse(
                    execution=executions_pb2.ExecutionDetail(
                        summary={"execution_id": "execution", "case_id": "case", "state": state},
                        cycle_id="cycle",
                        schemas=binding,
                        resolved_at={"sequence": 7},
                    )
                )

        class Schemas(SchemasServicer):
            async def Get(self, request: schemas_pb2.SchemasGetRequest, context: ServicerContext) -> schemas_pb2.SchemasGetResponse:
                owner.trace.append("Schemas")
                return schemas_pb2.SchemasGetResponse(
                    types=types, digest=digest, records=binding.records, streams=binding.streams, resolved_at=request.at
                )

        class Records(RecordsServicer):
            async def List(self, request: records_pb2.RecordsListRequest, context: ServicerContext) -> records_pb2.RecordsListResponse:
                owner.trace.append("Records")
                owner.tokens.append((request.page.page_token, request.at.SerializeToString()))
                index = 2 if request.page.page_token else 1
                record = captured(index)
                last = captured(index)
                last.payload = BoolValue(value=True).SerializeToString()
                return records_pb2.RecordsListResponse(
                    records=[record],
                    count=2,
                    last=last,
                    resolved_at={"positions": [{"sequence": 11 if owner.changed_cut and index == 2 else 10}]},
                    next_page_token="next" if index == 1 else "",
                )

            async def Watch(
                self, request: records_pb2.RecordsWatchRequest, context: ServicerContext
            ) -> AsyncIterator[records_pb2.RecordsWatchResponse]:
                # Each Pass Replays One More Row, Then Asks to Resync, Hits Its Deadline or Ends.
                owner.trace.append("Watch")
                passes = owner.trace.count("Watch")
                yield records_pb2.RecordsWatchResponse(records=[captured(index) for index in range(1, passes + 2)], opening=True)
                if owner.dropped("Watch"):
                    await context.abort(StatusCode.UNAVAILABLE, "Watch Records: The Connection Dropped")
                if passes == 1:
                    yield records_pb2.RecordsWatchResponse(resync_required={"code": "resync_required"})
                elif passes == 2:
                    await context.abort(StatusCode.DEADLINE_EXCEEDED, "Watch Records: Reopen After Its Deadline")

        class Samples(SamplesServicer):
            async def List(self, request: samples_pb2.SamplesListRequest, context: ServicerContext) -> samples_pb2.SamplesListResponse:
                owner.trace.append("Samples")
                owner.tokens.append((request.page.page_token, request.at.SerializeToString()))
                index = 2 if request.page.page_token else 1
                return samples_pb2.SamplesListResponse(
                    samples=[
                        {
                            "raw": {
                                "sample_id": f"sample-{index}",
                                "stream": "counter",
                                "sequence": index,
                                "timestamp": {"seconds": 1, "nanos": index},
                                "received_at": {"seconds": 2, "nanos": index},
                                "scope": {"execution_id": "execution"},
                                "values": {"values": {"value": {"unsigned_integer": 2**64 - 1}}},
                                "payload": UInt64Value(value=2**64 - 1).SerializeToString(),
                            }
                        }
                    ],
                    resolved_at={"positions": [{"sequence": 10}]},
                    next_page_token="next" if index == 1 else "",
                )

        host = server()
        add_ExecutionsServicer_to_server(Executions(), host)
        add_SchemasServicer_to_server(Schemas(), host)
        add_RecordsServicer_to_server(Records(), host)
        add_SamplesServicer_to_server(Samples(), host)
        port = host.add_insecure_port("127.0.0.1:0")
        await host.start()
        self.addAsyncCleanup(host.stop, None)
        self.endpoint = f"http://127.0.0.1:{port}"
        self.client = await connect(self.endpoint)
        self.addAsyncCleanup(self.client.close)
        self.execution = await self.client.executions.get("execution")

    async def test_records_decode_frozen_schema_and_retain_the_first_evidence_cut(self) -> None:
        self.assertEqual((self.execution.record_types, self.execution.streams), (("flag",), ("counter",)))
        rows = await self.execution.records("flag", row_type=bool).read(limit=2)
        self.assertEqual([row.value for row in rows], [False, True])
        self.assertEqual([row.timestamp_ns for row in rows], [1_000_000_001, 1_000_000_002])
        self.assertEqual(self.trace, ["Get", "Schemas", "Records", "Records"])
        self.assertEqual(self.tokens[0][1], b"")
        self.assertNotEqual(self.tokens[1][1], b"")
        query = self.execution.records("flag", row_type=bool)
        self.assertEqual(await query.count(), 2)
        self.assertTrue(await query.last())
        dynamic = await self.execution.records("flag").read()
        self.assertEqual(dynamic[0].value.DESCRIPTOR.full_name, BoolValue.DESCRIPTOR.full_name)
        self.changed_cut = True
        with self.assertRaises(OperationError):
            await self.execution.records("flag").read(limit=3)
        with self.assertRaises(OperationError):
            await self.execution.records("flag", row_type=int).read()

    async def test_declared_row_type_must_match_the_frozen_fields_not_only_the_name(self) -> None:
        definition = FileDescriptorProto(name="foreign.proto", package="google.protobuf", syntax="proto3")
        row = definition.message_type.add(name="BoolValue")
        row.field.add(name="value", number=1, type=9, label=1)
        pool = descriptor_pool.DescriptorPool()
        pool.Add(definition)
        foreign = message_factory.GetMessageClass(pool.FindMessageTypeByName("google.protobuf.BoolValue"))
        with self.assertRaises(OperationError):
            await self.execution.records("flag", row_type=foreign).read()

    async def test_samples_preserve_nanoseconds_unsigned_values_and_refuse_truncation(self) -> None:
        query = self.execution.samples("counter", fields=["value"])
        rows = await query.collect()
        self.assertEqual([row.values["value"] for row in rows], [2**64 - 1, 2**64 - 1])
        self.assertEqual(rows[0].timestamp_ns, 1_000_000_001)
        self.assertEqual(rows[0].value.DESCRIPTOR.full_name, UInt64Value.DESCRIPTOR.full_name)
        with self.assertRaises(ValueError):
            await query.collect(max_rows=1)
        frame = await query.to_polars()
        self.assertEqual(frame["value"].to_list(), [2**64 - 1, 2**64 - 1])
        self.assertEqual(str(frame["value"].dtype), "UInt64")
        self.assertEqual(frame["timestamp"].cast(int).to_list(), [1_000_000_001, 1_000_000_002])

    async def test_follow_reopens_without_repeats_until_a_pass_opened_after_close_ends(self) -> None:
        rows = [row async for row in self.execution.records("flag", row_type=bool).follow()]
        self.assertEqual([row.sequence for row in rows], [1, 2, 3, 4, 5])
        self.assertEqual(self.trace.count("Watch"), 4)

    async def test_follow_reconnects_without_repeats_until_the_host_stays_unreachable(self) -> None:
        # Reconnects Wait on a Virtual Clock; One Drop Waits Less Than the Window, Four Drops Together Wait Longer.
        self.enterContext(patch("dokime_sdk._transport.sleep", self.sleep))
        self.enterContext(patch("dokime_sdk._transport.monotonic", lambda: self.clock))
        window = 2 * _BACKOFF_FIRST_S
        client = await connect(self.endpoint, reconnect_timeout=window)
        self.addAsyncCleanup(client.close)
        execution = await client.executions.get("execution")

        # The Connection Drops Before the First Refresh and Inside Three Watch Passes
        self.drops = ["Get", "Watch", "Watch", "Watch"]
        rows = [row async for row in execution.records("flag", row_type=bool).follow()]
        self.assertEqual([row.sequence for row in rows], [1, 2, 3, 4, 5])
        self.assertEqual(self.drops, [])
        self.assertGreater(self.clock, window)

        # A Host That Stays Unreachable Ends the Follow Once the Window Has Passed
        self.unreachable = True
        started = self.clock
        with self.assertRaises(OperationError) as raised:
            [row async for row in execution.records("flag", row_type=bool).follow()]
        self.assertAlmostEqual(self.clock - started, window)
        self.assertEqual(raised.exception.value.classification, CLASSIFICATION_TRANSIENT)

        # Any Other Refresh Failure Ends the Follow at Once Under Its Own Operation
        self.unreachable = False
        self.failure = StatusCode.INTERNAL
        self.drops = ["Get"]
        started = self.clock
        with self.assertRaises(OperationError) as raised:
            [row async for row in execution.records("flag", row_type=bool).follow()]
        self.assertEqual(self.clock, started)
        self.assertEqual(raised.exception.value.operation, "executions.get")

    def dropped(self, call: str) -> bool:
        # The Next Queued Call Loses Its Connection; an Unreachable Host Loses Every Call.
        if self.drops[:1] == [call]:
            self.drops.pop(0)
            return True
        return self.unreachable

    async def sleep(self, delay_s: float) -> None:
        self.clock += delay_s


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
