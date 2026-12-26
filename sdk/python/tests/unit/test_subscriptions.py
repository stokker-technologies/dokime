# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Live Subscriptions Delegate Typed Demand Without Copying Library Items."""

# === Imports === #

# Standard Library Imports
from asyncio import Queue, create_task, ensure_future
from collections.abc import AsyncIterator
from unittest import IsolatedAsyncioTestCase
from unittest.mock import AsyncMock, Mock

# Third Party Imports
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import OperationError, plugin
from harmos._generated.proto.plugin.v1.invocation_pb2 import ChildResponse, Request
from harmos._generated.proto.plugin.v1.subscriptions_pb2 import SubscriptionsSubscribeRequest, SubscriptionsSubscribeResponse

from dokime_sdk import Gap, Plugin, StreamRow, Suite, templates
from dokime_sdk._generated.host import HostOperation, host_requirement

# Local Imports
from dokime_sdk._generated.proto.model.v1.execution_pb2 import TestCase
from dokime_sdk.operations import Context
from dokime_sdk.templates import Field, Stream, TestTemplate, stream

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Readings(Stream):
    value: Field[int] = Field("Value")


Peer = Readings.named("Peer Readings", identifier="peer.readings")


class SubscriptionTemplate(TestTemplate):
    pass


class SubscriptionSuite(Suite):
    templates = (SubscriptionTemplate,)


class SubscriptionPlugin(Plugin):
    version = "1.0.0"
    suites = (SubscriptionSuite,)

    @stream(Readings)
    async def readings(self, ctx: Context) -> AsyncIterator[Readings]:
        yield Readings(value=1)


class SubscriptionTests(IsolatedAsyncioTestCase):
    async def test_scoped_rows(self) -> None:
        output = Queue()
        contract = host_requirement(HostOperation.SUBSCRIPTIONS_SUBSCRIBE)
        transport = plugin.Context(Request(scope="execution", attempt=1), "subscription", {contract.id: contract.fingerprint}, output)
        context = Context(transport, SubscriptionPlugin())
        opening = create_task(context.subscribe(Peer, max_item_bytes=4096))
        child = (await output.get()).child
        demand = (await output.get()).child_demand
        self.assertEqual(demand.call, child.call)
        self.assertEqual(child.max_response_bytes, 4096)
        request = SubscriptionsSubscribeRequest.FromString(child.payload)
        self.assertEqual(request.stream, "peer.readings")
        self.assertEqual(request.row, Readings._message().DESCRIPTOR.full_name)
        await transport._reply(ChildResponse(call=child.call, item=SubscriptionsSubscribeResponse(opened=True).SerializeToString()))
        subscription = await opening
        self.addAsyncCleanup(subscription.close)
        reading = ensure_future(anext(subscription))
        await output.get()
        source = Timestamp(seconds=3, nanos=123)
        received = Timestamp(seconds=5, nanos=456)
        response = SubscriptionsSubscribeResponse(
            row={"payload": Readings(value=7)._encode().SerializeToString(), "source": source, "received": received}
        )
        await transport._reply(ChildResponse(call=child.call, item=response.SerializeToString()))
        self.assertEqual(await reading, StreamRow(Peer(value=7), source, received))
        reading = ensure_future(anext(subscription))
        await output.get()
        await transport._cancel("Scope Ended")
        self.assertEqual((await output.get()).child_cancel.call, child.call)
        with self.assertRaises(OperationError) as cancelled:
            await reading
        self.assertEqual(cancelled.exception.value.code, "cancelled")
        with self.assertRaises(StopAsyncIteration):
            await anext(subscription)

    async def test_bound_streams(self) -> None:
        owner = SubscriptionPlugin()
        transport = Mock(spec=plugin.Context)
        transport.attempt = 1
        transport.scope.return_value = "execution"
        transport.subscribe = AsyncMock()
        context = Context(transport, owner)
        template_context = templates.Context(transport, owner, owner._suites[0].templates[0], TestCase())
        for caller, declaration, identifier in (
            (context, Readings, "subscription.readings"),
            (template_context, Readings, "subscription.readings"),
            (context, Peer, "peer.readings"),
        ):
            await caller.subscribe(declaration, max_item_bytes=8192)
            transport.subscribe.assert_awaited_with(identifier, Readings._message(), max_item_bytes=8192)
        row = StreamRow(Readings(value=7), Timestamp(seconds=3), Timestamp(seconds=5))
        self.assertIs(type(row), plugin.StreamRow)
        self.assertIs(type(Gap(2)), plugin.Gap)

    async def test_unbound_stream(self) -> None:
        owner = SubscriptionPlugin()
        transport = Mock(spec=plugin.Context)
        transport.attempt = 1
        transport.subscribe = AsyncMock()
        context = Context(transport, owner)
        with self.assertRaises(ValueError):
            await context.subscribe(Readings.named("Unknown", identifier="unknown"), max_item_bytes=8192)
        transport.subscribe.assert_not_awaited()


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
