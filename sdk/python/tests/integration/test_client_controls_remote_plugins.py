# ***
#
# dokime-rust-workspace
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Host-Free Bound Client Compositions"""

# === Imports === #

# Standard Library Imports
import asyncio
import unittest
from collections.abc import AsyncIterator
from importlib.metadata import version

# Third Party Imports
from grpc import StatusCode
from grpc.aio import ServicerContext, server
from harmos._generated.proto.host.v1 import plugins_pb2 as harmos_plugins_pb2

# Local Imports
from dokime_sdk._connection import connect
from dokime_sdk._generated.proto.host.v1 import plugins_pb2
from dokime_sdk._generated.proto.host.v1.plugins_pb2_grpc import PluginsServicer, add_PluginsServicer_to_server
from dokime_sdk._plugin import Plugin
from dokime_sdk.operations import OperationError

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class ClientStory(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.entries: dict[str, harmos_plugins_pb2.PluginEntry] = {}
        self.trace: list[str] = []
        self.requests: list[plugins_pb2.PluginsCreateRequest] = []
        self.observing = asyncio.Event()
        self.ready = asyncio.Event()
        self.fail_ready = False
        self.offline = False
        owner = self

        class Plugins(PluginsServicer):
            async def Create(
                self, request: plugins_pb2.PluginsCreateRequest, context: ServicerContext
            ) -> harmos_plugins_pb2.PluginsCreateResponse:
                owner.trace.append("Create")
                owner.requests.append(request)
                owner.entries[request.name] = harmos_plugins_pb2.PluginEntry(
                    name=request.name,
                    placement=request.placement,
                    value=request.value,
                    state="PLUGIN_STATE_CONNECTING",
                    revision=b"created",
                    description={"id": request.name, "version": "1.0.0"},
                )
                return harmos_plugins_pb2.PluginsCreateResponse(entry=owner.entries[request.name])

            async def Watch(
                self, request: harmos_plugins_pb2.PluginsWatchRequest, context: ServicerContext
            ) -> AsyncIterator[harmos_plugins_pb2.PluginsWatchResponse]:
                owner.trace.append("Watch")
                yield harmos_plugins_pb2.PluginsWatchResponse(snapshot={"entries": [owner.entries[request.name]]})
                owner.observing.set()
                await owner.ready.wait()
                entry = owner.entries[request.name]
                if owner.offline:
                    entry.state = harmos_plugins_pb2.PLUGIN_STATE_OFFLINE
                elif owner.fail_ready:
                    entry.state = harmos_plugins_pb2.PLUGIN_STATE_UNAVAILABLE
                    entry.failure.CopyFrom(
                        type(entry.failure)(
                            classification="CLASSIFICATION_REFUSED",
                            code="setup_failed",
                            message="Setup Failed",
                            action="Repair Setup",
                            cause={"classification": "CLASSIFICATION_PERMANENT", "code": "device", "details": {"port": "1"}},
                        )
                    )
                else:
                    entry.state = harmos_plugins_pb2.PLUGIN_STATE_READY
                yield harmos_plugins_pb2.PluginsWatchResponse(change={"entry": entry})

            async def Get(
                self, request: harmos_plugins_pb2.PluginsGetRequest, context: ServicerContext
            ) -> harmos_plugins_pb2.PluginsGetResponse:
                owner.trace.append("Get")
                if request.name not in owner.entries:
                    await context.abort(StatusCode.NOT_FOUND, "Entry Is Absent")
                return harmos_plugins_pb2.PluginsGetResponse(entry=owner.entries[request.name])

            async def Delete(
                self, request: harmos_plugins_pb2.PluginsDeleteRequest, context: ServicerContext
            ) -> harmos_plugins_pb2.PluginsDeleteResponse:
                owner.trace.append("Delete")
                if request.expected_revision != owner.entries[request.name].revision:
                    await context.abort(StatusCode.ABORTED, "Revision Changed")
                del owner.entries[request.name]
                return harmos_plugins_pb2.PluginsDeleteResponse(receipt={})

        self.host = server()
        add_PluginsServicer_to_server(Plugins(), self.host)
        port = self.host.add_insecure_port("127.0.0.1:0")
        await self.host.start()
        self.addAsyncCleanup(self.host.stop, None)
        self.endpoint = f"http://127.0.0.1:{port}"
        self.client = await connect(self.endpoint)
        self.addAsyncCleanup(self.client.close)

    async def test_register_waits_for_ready_then_close_keeps_the_entry(self) -> None:
        self.assertFalse(hasattr(self.client.plugins, "upload"))
        self.assertFalse(hasattr(self.client.plugins, "install"))

        class ExamplePlugin(Plugin):
            version = "1.0.0"

        plugin = ExamplePlugin()
        self.assertEqual(plugin.identifier, "example")
        registration = asyncio.create_task(self.client.plugins.register(plugin, address="127.0.0.1:0", request_id="register"))
        await self.observing.wait()
        self.assertFalse(registration.done())
        self.ready.set()
        registered = await registration
        self.assertEqual(plugin.identifier, registered.identifier)
        self.assertEqual((registered.identifier, registered.version, registered.state), ("example", "1.0.0", "Ready"))
        self.assertEqual([(request.name, request.sdk_version) for request in self.requests], [("example", version("dokime-sdk"))])
        self.entries["other"] = harmos_plugins_pb2.PluginEntry(name="other", revision=b"other", state="PLUGIN_STATE_READY")
        await self.client.plugins.get("other")
        await registered.refresh()
        self.trace.clear()
        await self.client.close()
        await self.client.close()
        self.assertEqual(self.trace, [])
        self.assertEqual(sorted(self.entries), ["example", "other"])
        self.assertIsNone(registered._endpoint)

    async def test_lookup_of_an_owned_entry_preserves_its_sidecar_lifetime(self) -> None:
        class LookedUpPlugin(Plugin):
            identifier = "lookup"
            version = "1.0.0"
            label = "Display Label"

        self.ready.set()
        registered = await self.client.plugins.register(LookedUpPlugin(), address="127.0.0.1:0")
        looked_up = await self.client.plugins.get(registered.identifier)
        self.assertIs(looked_up, registered)
        self.assertEqual(looked_up.label, "Display Label")
        await looked_up.unregister()
        self.assertIsNone(registered._endpoint)
        self.assertEqual(self.entries, {})
        self.assertEqual(self.client.plugins._owned, {})

    async def test_close_unwinds_registration_that_is_waiting_for_readiness(self) -> None:
        class PendingPlugin(Plugin):
            identifier = "pending"
            version = "1.0.0"

        registration = asyncio.create_task(self.client.plugins.register(PendingPlugin(), address="127.0.0.1:0"))
        await self.observing.wait()
        await self.client.close()
        with self.assertRaises(asyncio.CancelledError):
            await registration
        self.assertEqual(list(self.entries), ["pending"])
        self.assertEqual(self.client.plugins._owned, {})

    async def test_reported_readiness_failure_keeps_causes_and_unwinds(self) -> None:
        class FailingPlugin(Plugin):
            identifier = "failing"
            version = "1.0.0"

        self.fail_ready = True
        self.ready.set()
        with self.assertRaises(OperationError) as failed:
            await self.client.plugins.register(FailingPlugin(), address="127.0.0.1:0", request_id="register-failure")
        self.assertEqual(failed.exception.value.details["request_id"], "register-failure")
        cause = failed.exception.value.cause
        self.assertTrue(failed.exception.value.HasField("cause"))
        self.assertEqual(cause.details, {"port": "1"})
        self.assertEqual(list(self.entries), ["failing"])
        self.assertNotIn("Delete", self.trace)

    async def test_offline_readiness_is_refused_and_the_listener_is_released(self) -> None:
        class WaitingPlugin(Plugin):
            identifier = "waiting"
            version = "1.0.0"

        self.offline = True
        self.ready.set()
        with self.assertRaises(OperationError):
            await self.client.plugins.register(WaitingPlugin(), address="127.0.0.1:0")
        self.assertEqual(list(self.entries), ["waiting"])
        self.assertEqual(self.client.plugins._owned, {})
        self.assertNotIn("Delete", self.trace)

    async def test_cancelling_registration_releases_its_sidecar_and_keeps_the_entry(self) -> None:
        class WaitingPlugin(Plugin):
            identifier = "waiting"
            version = "1.0.0"

        registration = asyncio.create_task(self.client.plugins.register(WaitingPlugin(), address="127.0.0.1:0"))
        await self.observing.wait()
        registration.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await registration
        self.assertEqual(list(self.entries), ["waiting"])
        self.assertEqual(self.client.plugins._owned, {})


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
