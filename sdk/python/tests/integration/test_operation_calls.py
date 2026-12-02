# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""A Plugin Calls Its Own Operations Typed and Other Plugins' Operations by Identifier."""

# === Imports === #

# Standard Library Imports
import json
from datetime import timedelta
from unittest import IsolatedAsyncioTestCase

# Third Party Imports
from grpc.aio import insecure_channel
from harmos._generated.proto.plugin.v1 import invocation_pb2
from harmos._generated.proto.plugin.v1.instance_pb2 import InstanceInvokeRequest, InstanceInvokeResponse
from harmos._payloads import decode, encode, message_class

# Local Imports
from dokime_sdk import Plugin
from dokime_sdk.operations import Context, Model, OperationPolicy, Request, operation

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Inspection(Model):
    label: str


class Inspect(Request[Inspection]):
    identifier: str


class Survey(Request[Inspection]):
    identifier: str


@operation("caller.measure")
async def measure(ctx: Context, request: Inspect) -> Inspection:
    return Inspection(label=request.identifier.title())


@operation("caller.survey")
async def survey(ctx: Context, request: Survey) -> Inspection:
    reading = await ctx.operation(Inspect(identifier=request.identifier), policy=OperationPolicy(timeout=timedelta(seconds=3)))
    status = await ctx.operation("device.status", {"label": reading.label})
    return Inspection(label=f"{reading.label} {status['state']}")


class CallerPlugin(Plugin):
    version = "1.0.0"
    operations = (measure, survey)


class OperationCallStory(IsolatedAsyncioTestCase):
    async def test_own_operations_travel_typed_and_peer_operations_travel_as_dicts(self) -> None:
        owner = CallerPlugin()
        declarations = owner.declarations()
        fingerprint = next(item.fingerprint for item in declarations.operations if item.id == "caller.measure")
        self.assertFalse(any(item.id == "device.status" for item in declarations.requires))
        endpoint = await owner._activate("127.0.0.1:0")
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        call = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Invoke",
            request_serializer=InstanceInvokeRequest.SerializeToString,
            response_deserializer=InstanceInvokeResponse.FromString,
        )()
        self.addCleanup(call.cancel)
        survey = invocation_pb2.Request(
            operation="caller.survey", payload=encode(Survey(identifier="bench")).SerializeToString(), invocation="survey", attempt=1
        )
        await call.write(InstanceInvokeRequest(request=survey))

        # The Own Call Carries the Request Model as Protobuf Under the Served Contract and Its Policy.
        frame = await call.read()
        assert isinstance(frame, InstanceInvokeResponse)
        self.assertEqual((frame.child.operation, frame.child.fingerprint), ("caller.measure", fingerprint))
        self.assertEqual(decode(Inspect, message_class(Inspect).FromString(frame.child.payload)), Inspect(identifier="bench"))
        self.assertEqual(frame.child.policy.timeout.seconds, 3)
        reply = encode(Inspection(label="Bench")).SerializeToString()
        await call.write(InstanceInvokeRequest(child=invocation_pb2.ChildResponse(call=frame.child.call, payload=reply)))

        # The Peer Call Carries Only an Identifier and a Dict, Which the Host Converts.
        frame = await call.read()
        assert isinstance(frame, InstanceInvokeResponse)
        self.assertEqual((frame.child.operation, json.loads(frame.child.json)), ("device.status", {"label": "Bench"}))
        self.assertFalse(frame.child.fingerprint or frame.child.payload)
        status = invocation_pb2.ChildResponse(call=frame.child.call, payload=b'{"state":"Ready"}')
        await call.write(InstanceInvokeRequest(child=status))

        # The Handler Read the Typed Reply's Field and Answers With Its Own Reply Model.
        frame = await call.read()
        assert isinstance(frame, InstanceInvokeResponse)
        self.assertFalse(frame.response.HasField("failure"), frame.response.failure)
        self.assertEqual(decode(Inspection, message_class(Inspection).FromString(frame.response.payload)), Inspection(label="Bench Ready"))


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
