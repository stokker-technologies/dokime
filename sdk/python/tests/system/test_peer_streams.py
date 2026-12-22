# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Capture a Peer Plugin's Deterministic Rows Through the Real Product Host."""

# === Imports === #

# Standard Library Imports
import asyncio
import unittest
from collections.abc import AsyncIterator
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from typing import Protocol, cast

# Third Party Imports
import harmos

# Local Imports
from dokime_sdk import Client, Plugin, Suite
from dokime_sdk._generated.proto.host.v1.documents_pb2 import DocumentScope
from dokime_sdk.operations import Context
from dokime_sdk.templates import Document, Field, Section, Stream, TestTemplate, TimeSeries, step, stream

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class System(Stream):
    identifier = "peer_fixture.system"
    load: Field[float] = Field("System Load")


class PeerFixturePlugin(Plugin):
    version = "1.0.0"
    opened: list[str]
    closed: list[str]
    sampled: asyncio.Event

    @stream(System)
    async def system(self, ctx: Context) -> AsyncIterator[System]:
        try:
            scope = ctx._transport.scope()
        except harmos.OperationError:
            await asyncio.Future()
            return
        self.opened.append(scope)
        try:
            yield System(load=42.0)
            self.sampled.set()
            await asyncio.Future()
        finally:
            self.closed.append(scope)


class PeerCheck(TestTemplate):
    streams = (System,)
    execution_document = Document("Evidence", sections=[Section("System", cards=[TimeSeries(y=System.load)])])

    @step("Read Peer")
    async def read(self, ctx: Context) -> None:
        caller = cast(CaptureFixturePlugin, ctx.plugin)
        caller.entered.set()
        await caller.proceed.wait()


class CaptureSuite(Suite):
    templates = (PeerCheck,)


class CaptureFixturePlugin(Plugin):
    version = "1.0.0"
    suites = (CaptureSuite,)
    entered: asyncio.Event
    proceed: asyncio.Event


class Host(Protocol):
    @property
    def client(self) -> Client: ...


class HostFactory(Protocol):
    async def start(self, story: unittest.IsolatedAsyncioTestCase) -> Host: ...


class PeerStreamsStory(unittest.IsolatedAsyncioTestCase):
    async def test_peer_stream_rows_survive_seal_and_cancel_releases_demand(self) -> None:
        # Start the Real Product Host and Register Two Independent Fixtures.
        specification = spec_from_file_location("peer_stream_host", Path(__file__).resolve().parents[1] / "support/host.py")
        assert specification is not None and specification.loader is not None
        module = module_from_spec(specification)
        specification.loader.exec_module(module)
        host = await cast(HostFactory, module.Host).start(self)
        client = host.client
        peer = PeerFixturePlugin()
        peer.opened, peer.closed = [], []
        peer.sampled = asyncio.Event()
        registration = await client.plugins.register(peer)
        caller = CaptureFixturePlugin()
        caller.entered, caller.proceed = asyncio.Event(), asyncio.Event()
        await client.plugins.register(caller)
        cycle = await client.cycle(label="Peer Streams")
        cases = await client.cases.materialize(PeerCheck)

        # Complete and Stop Runs; Frozen Schemas Decode Every Stored Peer Row.
        for stopped in (False, True):
            peer.sampled.clear()
            caller.entered.clear()
            caller.proceed.clear()
            execution = await cycle.execution(cases[0])
            await execution.start()
            await peer.sampled.wait()
            await caller.entered.wait()
            if stopped:
                await execution.stop()
            else:
                caller.proceed.set()
            async for _ in execution.watch():
                pass
            await execution.seal()
            rows = await execution.samples(System).collect()
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0].values["load"], 42.0)
            self.assertEqual(rows[0].value, System(load=42.0))
            self.assertEqual(peer.opened, peer.closed)
        await registration.unregister()
        await cycle.seal()
        # Reopening After Removing the Producer Uses Only the Frozen Row Types.
        reopened = await client.executions.get(execution.identifier)
        rows = await reopened.samples("peer_fixture.system").collect()
        self.assertEqual(getattr(rows[0].value, "load"), 42.0)
        # Render the Execution Document's Peer Stream Plot From Frozen Evidence.
        scope = DocumentScope(cycle_id=cycle.identifier, execution_id=execution.identifier)
        frames = await client._transport.documents.get(scope, False, [], "", 0, 0)
        self.assertFalse(frames.next_page_token)
        plots = [
            frame.frame.binding.result.plot.request
            for frame in frames.frames
            if frame.frame.WhichOneof("kind") == "binding" and frame.frame.binding.result.WhichOneof("kind") == "plot"
        ]
        self.assertEqual(len(plots), 1)
        rendered = await client._transport.plots.snapshots.list(plots)
        self.assertEqual(len(rendered.envelopes), 1)
        self.assertEqual(rendered.envelopes[0].payload.frame.point_count, 1)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
