# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Plain and Model Values Across Product Declarations, the Carrier and the Client."""

# === Imports === #

# Standard Library Imports
import unittest
from collections.abc import AsyncIterator
from hashlib import sha256
from types import SimpleNamespace
from typing import Any, cast
from unittest.mock import AsyncMock

# Third Party Imports
import harmos.plugin
from google.protobuf.json_format import MessageToDict
from google.protobuf.message import Message
from google.protobuf.timestamp_pb2 import Timestamp
from grpc.aio import insecure_channel
from harmos import VISIBILITY_PROTECTED
from harmos._columns import columns_type
from harmos._generated.proto.host.v1.time_pb2 import TimeGetResponse
from harmos._generated.proto.model.v1.failure_pb2 import Failure
from harmos._generated.proto.plugin.v1.instance_pb2 import (
    InstanceInvokeRequest,
    InstanceInvokeResponse,
    InstanceSamplesRequest,
    InstanceSamplesResponse,
)
from harmos._generated.proto.plugin.v1.invocation_pb2 import ChildResponse, Request
from harmos._generated.proto.plugin.v1.subscriptions_pb2 import SubscriptionsSubscribeResponse
from harmos.plugin import encode

import dokime_sdk.operations

# Local Imports
from dokime_sdk import Client, Execution, Gap, Plugin, StreamRow, Suite
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2 import RecordsAppendResponse, RecordsListResponse
from dokime_sdk._generated.proto.host.v1.evidence.samples_pb2 import SamplesListResponse
from dokime_sdk._generated.proto.host.v1.executions.schemas_pb2 import SchemasGetResponse
from dokime_sdk._generated.proto.host.v1.executions_pb2 import ExecutionDetail, FrozenSchemas
from dokime_sdk._generated.proto.model.v1.record_contracts_pb2 import RecordContracts, StreamContracts
from dokime_sdk.operations import OperationError, Visibility, operation
from dokime_sdk.templates import (
    Context,
    Field,
    Observer,
    Parameter,
    Prompt,
    PromptCancelled,
    Record,
    Stream,
    TestTemplate,
    Window,
    criterion,
    step,
)

# Type Checking Imports


# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Poll(dokime_sdk.operations.Request[None]):
    disconnected: bool


class Fail(dokime_sdk.operations.Request[None]):
    pass


class PlainValueStory(unittest.IsolatedAsyncioTestCase):
    async def test_plugin_failure_mapper_runs_once_on_the_library_carrier(self) -> None:
        mapped: list[Exception] = []

        def remote_failure(error: Exception) -> OperationError | None:
            mapped.append(error)
            if isinstance(error, ConnectionError):
                return OperationError("transient", code="disconnected", message=str(error), action="Reconnect the Device")
            return None

        @operation("example.read", visibility=Visibility.PUBLIC)
        async def read(ctx: dokime_sdk.operations.Context, request: Poll) -> None:
            if request.disconnected:
                raise ConnectionError("Device Is Disconnected")
            raise ValueError("Invalid Channel")

        class ReadPlugin(Plugin):
            identifier = "example"
            version = "1.0.0"
            operations = (read,)
            failure = remote_failure

        endpoint = await ReadPlugin()._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        invoke = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Invoke",
            request_serializer=InstanceInvokeRequest.SerializeToString,
            response_deserializer=InstanceInvokeResponse.FromString,
        )
        for disconnected in (True, False):
            call = invoke()
            try:
                await call.write(
                    InstanceInvokeRequest(
                        request=Request(
                            operation="example.read",
                            invocation="read",
                            attempt=1,
                            payload=encode(Poll(disconnected=disconnected)).SerializeToString(),
                        )
                    )
                )
                response = await call.read()
                assert isinstance(response, InstanceInvokeResponse)
                failure = OperationError(response.response.failure)
                self.assertEqual(failure.operation, "example.read")
                self.assertEqual(failure.kind, "transient" if disconnected else "permanent")
                self.assertEqual(failure.message, "Device Is Disconnected" if disconnected else "Invalid Channel")
                self.assertTrue(failure.action)
                if disconnected:
                    self.assertEqual(failure.action, "Reconnect the Device")
            finally:
                call.cancel()
        self.assertEqual([type(error) for error in mapped], [ConnectionError, ValueError])

    async def test_observer_presence(self) -> None:
        class Reading(Stream):
            identifier = "readings.reading"
            value: Field[float | None] = Field("Reading", default=None)

        Listed = Reading.named("Listed Rows", identifier="listed")
        Arrays = Reading.named("Arrays", identifier="arrays")
        pending = iter((None, 0.0, 2.5))

        class ReadingObserver(Observer):
            streams = (Reading,)

            async def sample(self, ctx: dokime_sdk.operations.Context) -> Reading:
                return Reading(value=next(pending))

        # An Observer Taking a Window Answers It at Once, With Rows or With One Array per Field.
        class ListedObserver(Observer):
            streams = (Listed,)

            async def sample(self, ctx: dokime_sdk.operations.Context, window: Window) -> list[Reading]:
                return [Listed(), Listed(value=0.0), Listed(value=2.5)]

        class ArraysObserver(Observer):
            streams = (Arrays,)

            async def sample(self, ctx: dokime_sdk.operations.Context, window: Window) -> dict[str, list[float | None]]:
                return {"value": [None, 0.0, 2.5]}

        class ReadingsPlugin(Plugin):
            observers = (ReadingObserver, ListedObserver, ArraysObserver)
            version = "1.0.0"

        endpoint = await ReadingsPlugin()._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        samples = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Samples",
            request_serializer=InstanceSamplesRequest.SerializeToString,
            response_deserializer=InstanceSamplesResponse.FromString,
        )
        column_type = columns_type(Reading._message(), "readings.reading")
        for name in ("reading", "listed", "arrays"):
            call = samples()
            try:
                await call.write(InstanceSamplesRequest(open={"stream": f"readings.{name}"}))
                await call.write(InstanceSamplesRequest(demand={"streams": [f"readings.{name}"]}))
                demand = await call.read()
                assert isinstance(demand, InstanceSamplesResponse) and demand.HasField("demand")
                await call.write(InstanceSamplesRequest(window={"start": {}, "count": 3, "period": {"seconds": 1}}))
                response = await call.read()
                assert isinstance(response, InstanceSamplesResponse)
                self.assertTrue(response.HasField("batch"), response)
                decoded = column_type.FromString(response.batch.columns)
                values = list(getattr(decoded, "value"))
                self.assertEqual([value.HasField("value") for value in values], [False, True, True])
                self.assertEqual([getattr(value, "value") if value.HasField("value") else None for value in values], [None, 0.0, 2.5])
            finally:
                call.cancel()

    async def test_plugin_hooks_are_protected_operations_with_the_author_context(self) -> None:
        events: list[str] = []

        class LifecyclePlugin(Plugin):
            version = "1.0.0"

            async def initialize(self, ctx: dokime_sdk.operations.Context) -> None:
                self.assert_context(ctx)
                events.append("initialize")

            async def finalize(self, ctx: dokime_sdk.operations.Context) -> None:
                self.assert_context(ctx)
                events.append("finalize")

            def assert_context(self, ctx: dokime_sdk.operations.Context) -> None:
                if ctx.plugin is not self:
                    raise ValueError("Invoke Lifecycle: Preserve the Author Plugin")

        plugin = LifecyclePlugin()
        declarations = plugin.declarations()
        endpoint = await plugin._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        invoke = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Invoke",
            request_serializer=InstanceInvokeRequest.SerializeToString,
            response_deserializer=InstanceInvokeResponse.FromString,
        )
        for name in ("initialize", "finalize"):
            identifier = f"{plugin.identifier}.{name}"
            declaration = next(value for value in declarations.operations if value.id == identifier)
            self.assertEqual(declaration.request, "google.protobuf.Empty")
            self.assertEqual(declaration.response, "google.protobuf.Empty")
            self.assertEqual(declaration.visibility, VISIBILITY_PROTECTED)
            call = invoke()
            try:
                await call.write(InstanceInvokeRequest(request=Request(operation=identifier, invocation=name, attempt=1)))
                response = await call.read()
                assert isinstance(response, InstanceInvokeResponse)
                self.assertFalse(response.response.HasField("failure"), response.response.failure)
            finally:
                call.cancel()
        self.assertEqual(events, ["initialize", "finalize"])

    async def test_author_failures_keep_classification_and_causes_on_the_carrier(self) -> None:
        @operation("example.failure", visibility=Visibility.PUBLIC)
        async def fail(ctx: dokime_sdk.operations.Context, request: Fail) -> None:
            raise OperationError(
                Failure(
                    classification="CLASSIFICATION_TRANSIENT",
                    code="outer_failure",
                    message="Read Failed",
                    action="Retry Read",
                    cause=Failure(
                        classification="CLASSIFICATION_REFUSED", code="inner_failure", message="Device Refused", action="Check Device"
                    ),
                    details={"device": "42"},
                    diagnostics="trace_42",
                )
            )

        class FailurePlugin(Plugin):
            identifier = "example"
            version = "1.0.0"
            operations = [fail]

        author = FailurePlugin()
        endpoint = await author._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        invoke = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Invoke",
            request_serializer=InstanceInvokeRequest.SerializeToString,
            response_deserializer=InstanceInvokeResponse.FromString,
        )
        call = invoke()
        try:
            await call.write(InstanceInvokeRequest(request=Request(operation="example.failure", invocation="failure", attempt=1)))
            response = await call.read()
            assert isinstance(response, InstanceInvokeResponse)
            failure = response.response.failure
            self.assertEqual(failure.code, "outer_failure")
            self.assertEqual(failure.cause.code, "inner_failure")
            self.assertEqual(dict(failure.details), {"device": "42"})
            self.assertEqual(failure.diagnostics, "trace_42")
            self.assertNotEqual(failure.classification, failure.cause.classification)
        finally:
            call.cancel()

    async def test_scalar_streams_use_declared_payload_types(self) -> None:
        class Accepted(Stream):
            value: Field[bool] = Field("Accepted")

        class Voltage(Stream):
            value: Field[float] = Field("Voltage", unit="V")

        class AcceptedObserver(Observer):
            streams = (Accepted,)

            async def sample(self, ctx: dokime_sdk.operations.Context) -> Accepted:
                return Accepted(value=True)

        class VoltageObserver(Observer):
            streams = (Voltage,)

            async def sample(self, ctx: dokime_sdk.operations.Context) -> Voltage:
                return Voltage(value=2.5)

        class ReadingsTestTemplate(TestTemplate):
            observers = (VoltageObserver, AcceptedObserver)

            @step("Start")
            async def start(self, ctx: Context) -> None:
                pass

        class ReadingsSuite(Suite):
            templates = [ReadingsTestTemplate]

        class StreamsPlugin(Plugin):
            version = "1.0.0"
            suites = [ReadingsSuite]

        plugin = StreamsPlugin()
        endpoint = await plugin._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        template = plugin._suites[0].templates[0]
        case = template.build({}).message
        origin = {"plugin_run": {"plugin": plugin.identifier, "template": template.identifier, "test_case": case}}
        invoke = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Invoke",
            request_serializer=InstanceInvokeRequest.SerializeToString,
            response_deserializer=InstanceInvokeResponse.FromString,
        )
        call = invoke()
        try:
            definition = next(item for item, _ in plugin._plugin._registrations()[0] if item.id == "streams.readings.readings.start")
            request = cast(Any, definition.request)(
                execution="execution", step="streams.readings.readings.start", test_case=case, origin=origin
            )
            await call.write(
                InstanceInvokeRequest(
                    request=Request(
                        operation="streams.readings.readings.start",
                        payload=request.SerializeToString(),
                        invocation="start",
                        scope="execution",
                        attempt=1,
                    )
                )
            )
            response = await call.read()
            assert isinstance(response, InstanceInvokeResponse)
            self.assertFalse(response.response.HasField("failure"), response.response.failure)
        finally:
            call.cancel()
        samples = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Samples",
            request_serializer=InstanceSamplesRequest.SerializeToString,
            response_deserializer=InstanceSamplesResponse.FromString,
        )
        for name, row, expected in (("voltage", Voltage._message(), [2.5, 2.5]), ("accepted", Accepted._message(), [True, True])):
            call = samples()
            try:
                await call.write(InstanceSamplesRequest(open={"stream": f"streams.{name}", "scope": "execution"}))
                await call.write(InstanceSamplesRequest(demand={"streams": [f"streams.{name}"]}))
                demand = await call.read()
                assert isinstance(demand, InstanceSamplesResponse) and demand.HasField("demand")
                await call.write(InstanceSamplesRequest(window={"start": {}, "count": 2, "period": {"seconds": 1}}))
                response = await call.read()
                assert isinstance(response, InstanceSamplesResponse)
                self.assertEqual(response.batch.count, 2)
                values = columns_type(row, f"streams.{name}").FromString(response.batch.columns)
                self.assertEqual(MessageToDict(values)["value"], expected)
            finally:
                call.cancel()

    async def test_records_roundtrip_plain_values_and_bound_step_filters(self) -> None:
        story = self

        class Answers(Record):
            flag: Field[bool] = Field("Flag")
            text: Field[str] = Field("Text")
            integer: Field[int] = Field("Integer")
            number: Field[float] = Field("Number")

        class Reading(Prompt):
            label = "Reading"
            voltage: Parameter[float] = Parameter("Voltage", unit="V", min=0)
            remark: Parameter[str] = Parameter("Remark", default="")

        class CaptureTestTemplate(TestTemplate):
            records = (Answers,)

            @step("Save")
            async def save(self, ctx: Context) -> None:
                answer = await ctx.prompt("Continue?", choices=["Yes", "No"])
                story.assertIs(ctx.plugin, plugin)
                with story.assertRaises(ValueError):
                    Answers(flag=True, text="", integer=True, number=0.0)
                with story.assertRaisesRegex(PromptCancelled, "Prompt Reading: The Operator Cancelled It"):
                    await ctx.prompt(Reading(), description="Cancel This One")
                reading = await ctx.prompt(Reading(remark="Before"))
                story.assertEqual(reading, Reading(voltage=4.0, remark="Before"))
                await ctx.record(Answers(flag=answer == "Yes", text=reading.remark, integer=2**60 + 3, number=2.125))

            @criterion("Matches")
            async def matches(self, ctx: Context) -> bool:
                saved = await ctx.records(Answers, step=self.save).last()
                return saved == Answers(flag=False, text="Before", integer=2**60 + 3, number=2.125)

        class CaptureSuite(Suite):
            templates = [CaptureTestTemplate]

        class RecordsPlugin(Plugin):
            version = "1.0.0"
            suites = [CaptureSuite]

        plugin = RecordsPlugin()
        endpoint = await plugin._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        invoke = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Invoke",
            request_serializer=InstanceInvokeRequest.SerializeToString,
            response_deserializer=InstanceInvokeResponse.FromString,
        )
        template = plugin._suites[0].templates[0]
        case = template.build({}).message
        origin = {"plugin_run": {"plugin": plugin.identifier, "template": template.identifier, "test_case": case}}
        definitions = {item.id: item for item, _ in plugin._plugin._registrations()[0]}
        requests: list[tuple[str, Message]] = [
            (
                "records.capture.capture.save",
                cast(Any, definitions["records.capture.capture.save"].request)(
                    execution="execution", step="records.capture.capture.save", test_case=case, origin=origin
                ),
            ),
            (
                "records.capture.capture.matches",
                cast(Any, definitions["records.capture.capture.matches"].request)(
                    execution="execution", criterion="records.capture.capture.matches", test_case=case, origin=origin
                ),
            ),
        ]
        requirements = {item.id: item for item in plugin._plugin.requires}
        records: dict[str, bytes] = {}
        for operation_id, request in requests:
            call = invoke()
            try:
                await call.write(
                    InstanceInvokeRequest(
                        request=Request(
                            operation=operation_id,
                            payload=request.SerializeToString(),
                            invocation=operation_id,
                            scope="execution",
                            attempt=1,
                        )
                    )
                )
                while True:
                    frame = await call.read()
                    assert isinstance(frame, InstanceInvokeResponse), "Invoke Template: Expected a Response Before End of Stream"
                    if frame.HasField("response"):
                        self.assertFalse(frame.response.HasField("failure"), frame.response.failure)
                        if operation_id == "records.capture.capture.matches":
                            self.assertTrue(cast(Any, definitions[operation_id].response.FromString(frame.response.payload)).passed)
                        break
                    requirement = requirements[frame.child.operation]
                    kind = frame.child.operation
                    child = cast(Any, requirement.request.FromString(frame.child.payload))
                    response = cast(Any, requirement.response())
                    if kind == "harmos.plugin.v1.Time/Get":
                        response = TimeGetResponse(now=Timestamp())
                    elif kind == "dokime.host.v1.Prompts/Create":
                        asked = child
                        definition = asked.definition
                        self.assertEqual(definition.metadata.identifier, asked.prompt)
                        response.accepted = definition.message != "Cancel This One"
                        if definition.fields:
                            self.assertEqual(asked.prompt, "records.capture.capture.reading")
                            voltage, remark = definition.fields
                            self.assertEqual((voltage.unit, voltage.required, voltage.HasField("expression")), ("V", True, False))
                            response.values["voltage"].number = 4.0
                            response.values["remark"].CopyFrom(remark.expression.literal)
                        else:
                            self.assertEqual(asked.prompt, "records.capture.capture.question")
                            response.choice = "No"
                    elif kind == "dokime.host.v1.evidence.Records/Append":
                        records[child.kind] = child.payload
                    elif kind == "dokime.host.v1.evidence.Records/List":
                        self.assertEqual(child.selection.scope.step_id, "records.capture.capture.save")
                        last = records.get(child.record_type)
                        response.count = int(last is not None)
                        if last is not None:
                            response.last.payload = last
                            response.last.record_type = child.record_type
                            response.last.scope.execution_id = "execution"
                    else:
                        self.fail(f"Unexpected Host Call: {kind}")
                    await call.write(
                        InstanceInvokeRequest(child=ChildResponse(call=frame.child.call, payload=response.SerializeToString()))
                    )
            finally:
                call.cancel()
        self.assertEqual(
            set(records),
            {"records.answers"},
        )

    async def test_model_rows_reach_peers_and_clients_as_models(self) -> None:
        class Coolant(Stream):
            celsius: Field[float] = Field("Coolant Temperature", unit="°C")
            loop: Field[str] = Field("Loop")

        class Peak(Record):
            celsius: Field[float] = Field("Peak Temperature", unit="°C")

        class CoolantObserver(Observer):
            streams = (Coolant,)
            records = (Peak,)

            async def sample(self, ctx: dokime_sdk.operations.Context) -> Coolant:
                await ctx.record(Peak(celsius=81.5))
                return Coolant(celsius=81.5, loop="primary")

        class CoolantPlugin(Plugin):
            version = "1.0.0"
            observers = (CoolantObserver,)

        # The Catalog Names the Message Each Class Built, With Its Labels and Units.
        author = CoolantPlugin()
        declarations = author.declarations()
        contracts = next(item for item in declarations.sections if item.type == RecordContracts.DESCRIPTOR.full_name)
        self.assertEqual(RecordContracts.FromString(contracts.payload).records[0].message, "dokime.user.Peak")
        self.assertEqual([item.row for item in declarations.streams], ["dokime.user.Coolant"])
        described = next(item for item in declarations.sections if item.type == StreamContracts.DESCRIPTOR.full_name)
        (stream,) = StreamContracts.FromString(described.payload).streams
        self.assertEqual(stream.identifier, "coolant.coolant")
        self.assertEqual(
            [(field.identifier, field.label, field.unit) for field in stream.fields],
            [("celsius", "Coolant Temperature", "°C"), ("loop", "Loop", "")],
        )

        # One Observer Sample Publishes a Reading and Records It.
        definition, sample, _ = author._plugin._registrations()[1][0]
        transport = harmos.plugin.Context(Request(attempt=1), author.identifier, {})
        transport.now = AsyncMock(return_value=Timestamp(seconds=1))
        transport._call = AsyncMock(return_value=RecordsAppendResponse(ordinal=1))
        await cast(Any, definition.on_start)(transport)
        published = (await cast(Any, sample)(transport)).SerializeToString()
        recorded = cast(Any, transport._call.await_args).args[1].payload

        # A Peer Subscribed to the Readings Receives Models Between Gaps.
        async def incoming() -> AsyncIterator[SubscriptionsSubscribeResponse]:
            yield SubscriptionsSubscribeResponse(row={"payload": published, "source": {"seconds": 1}, "received": {"seconds": 2}})
            yield SubscriptionsSubscribeResponse(missed=3)

        subscription = harmos.plugin.Subscription
        transport.subscribe = AsyncMock(side_effect=lambda stream, row, max_item_bytes: subscription(cast(Any, incoming()), row))
        observer = dokime_sdk.operations.Context(transport, author)
        rows = await observer.subscribe(Coolant, max_item_bytes=4096)
        expected = Coolant(celsius=81.5, loop="primary")
        row = StreamRow(expected, Timestamp(seconds=1), Timestamp(seconds=2))
        self.assertEqual([item async for item in rows], [row, Gap(3)])

        # A Client Checks the Frozen Bindings Against the Declared Model and Reads Models Back.
        frozen = FrozenSchemas(
            digest=sha256(declarations.types.SerializeToString()).digest(),
            records=[{"record_type": "coolant.peak", "message_name": "dokime.user.Peak"}],
            streams=[{"stream": "coolant.coolant", "message_name": "dokime.user.Coolant"}],
        )
        detail = ExecutionDetail(summary={"execution_id": "execution", "case_id": "case"}, cycle_id="cycle", schemas=frozen)
        scope = {"execution_id": "execution"}
        schemas = SchemasGetResponse(
            types=declarations.types, digest=frozen.digest, records=frozen.records, streams=frozen.streams, resolved_at=detail.resolved_at
        )
        records = RecordsListResponse(records=[{"record_type": "coolant.peak", "scope": scope, "payload": recorded}])
        samples = SamplesListResponse(samples=[{"stream": "coolant.coolant", "scope": scope, "payload": published}])
        host = SimpleNamespace(
            executions=SimpleNamespace(schemas=SimpleNamespace(get=AsyncMock(return_value=schemas))),
            evidence=SimpleNamespace(
                records=SimpleNamespace(list=AsyncMock(return_value=records)), samples=SimpleNamespace(list=AsyncMock(return_value=samples))
            ),
        )
        execution = Execution._bind(Client._bind(cast(Any, host), "", 1.0), detail)
        peaks = await execution.records("coolant.peak", row_type=Peak).read()
        readings = await execution.samples("coolant.coolant", row_type=Coolant).collect()
        self.assertEqual([item.value for item in (*peaks, *readings)], [Peak(celsius=81.5), expected])


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
