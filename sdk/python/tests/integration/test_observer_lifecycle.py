# SPDX-License-Identifier: Apache-2.0

"""Observer State Follows Library Sampling Demand Across Real Carrier Frames."""

# === Imports === #

import asyncio
import runpy
from collections.abc import Sequence
from pathlib import Path
from unittest import IsolatedAsyncioTestCase

from grpc.aio import insecure_channel
from harmos._columns import columns_type
from harmos._generated.proto.plugin.v1.instance_pb2 import InstanceSamplesRequest, InstanceSamplesResponse

import dokime_sdk.templates
from dokime_sdk import Plugin, Suite
from dokime_sdk._values import Termination
from dokime_sdk.operations import Context
from dokime_sdk.templates import Field, Observer, Record, Stream, TestTemplate, step

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Count(Stream):
    identifier = "counter"
    value: Field[int] = Field("Count")


class Alarm(Stream):
    text: Field[str] = Field("Alarm")


class Event(Record):
    value: Field[int] = Field("Count")


class ObserverLifecycleStory(IsolatedAsyncioTestCase):
    async def test_observer_record_reaches_two_capturing_executions_only(self) -> None:
        entered: asyncio.Queue[str] = asyncio.Queue()
        permits: asyncio.Queue[None] = asyncio.Queue()
        published: asyncio.Queue[tuple[str, ...]] = asyncio.Queue()
        release = asyncio.Event()

        class Counter(Observer):
            streams = (Count,)
            records = (Event,)

            def __init__(self) -> None:
                self.value = 0

            async def sample(self, ctx: Context) -> Count:
                await permits.get()
                self.value += 1
                await ctx.record(Event(value=self.value))
                await published.put(ctx._transport.capturing_executions)
                return Count(value=self.value)

        class Capture(TestTemplate):
            observers = (Counter,)

            @step("Hold Capture")
            async def hold(self, ctx: "dokime_sdk.templates.Context") -> None:
                await entered.put(ctx.execution)
                await release.wait()

        class Ignore(Capture):
            observers = ()

        class CounterSuite(Suite):
            templates = (Capture, Ignore)

        class CounterPlugin(Plugin):
            version = "1.0.0"
            suites = (CounterSuite,)

        # Register the Plugin With a Manually Advanced Product Host.
        support = Path(__file__).resolve().parents[1] / "support/host.py"
        host = await runpy.run_path(str(support))["Host"].start(self, manual_clock=True)
        await host.client.plugins.register(CounterPlugin())
        cycle = await host.client.cycle(label="Observer Records")
        capturing = (await host.client.cases.create(Capture))[0]
        ignoring = (await host.client.cases.create(Ignore))[0]
        executions = [await cycle.execution(case) for case in (capturing, capturing, ignoring)]
        try:
            # Enter All Three Executions Before Publishing the Measured Window.
            for execution in executions:
                await execution.start()
            self.assertEqual({await entered.get() for _ in executions}, {execution.identifier for execution in executions})
            await host.advance(1_000_000_000)
            await permits.put(None)
            await published.get()
            await host.advance(2_000_000_000)
            await permits.put(None)
            recipients = await published.get()
            self.assertEqual(set(recipients), {execution.identifier for execution in executions[:2]})
        finally:
            release.set()

        # Seal and Inspect the Host's Persisted Record Fan-Out.
        for execution in executions:
            async for _ in execution.watch():
                pass
            await execution.seal()
        for execution in executions[:2]:
            self.assertEqual(await execution.records(Event).last(), Event(value=2))
        self.assertEqual(await executions[2].records("counter.event").count(), 0)
        await cycle.seal()

    async def test_one_read_fills_several_streams_and_a_record(self) -> None:
        entered = asyncio.Event()
        ticks: asyncio.Queue[int] = asyncio.Queue()
        release = asyncio.Event()

        class Supply(Observer):
            streams = (Count, Alarm)
            records = (Event,)

            def __init__(self) -> None:
                self.tick = 0

            async def sample(self, ctx: Context) -> Sequence[Stream]:
                self.tick += 1
                try:
                    if self.tick == 2:
                        raise RuntimeError("Supply Disconnected")
                    if self.tick == 3:
                        await ctx.record(Event(value=self.tick))
                        return Count(value=self.tick), Alarm(text="Over Voltage"), Alarm(text="Over Current")
                    return (Count(value=self.tick),)
                finally:
                    await ticks.put(self.tick)

        class Capture(TestTemplate):
            observers = (Supply,)

            @step("Hold Capture")
            async def hold(self, ctx: "dokime_sdk.templates.Context") -> None:
                entered.set()
                await release.wait()

        class CounterSuite(Suite):
            templates = (Capture,)

        class CounterPlugin(Plugin):
            version = "1.0.0"
            suites = (CounterSuite,)

        support = Path(__file__).resolve().parents[1] / "support/host.py"
        host = await runpy.run_path(str(support))["Host"].start(self, manual_clock=True)
        await host.client.plugins.register(CounterPlugin())
        cycle = await host.client.cycle(label="Several Streams")
        execution = await cycle.execution((await host.client.cases.create(Capture))[0])
        try:
            await execution.start()
            await entered.wait()
            for tick in range(1, 5):
                await host.advance(tick * 1_000_000_000)
                self.assertEqual(await ticks.get(), tick)
            # The Host Drops Samples Still Under Way When a Capture Ends, So Hold the Step Until the Last One Is Stored.
            async for row in execution.samples(Count).follow():
                if row.value.value == 4:
                    break
        finally:
            release.set()
        async for _ in execution.watch():
            pass
        outcome = await execution.seal()
        self.assertEqual(outcome.termination, Termination.COMPLETED, outcome.reason)

        # The Failed Tick Is Missing From Both Streams, and Each Row Landed in the Stream Its Class Names.
        counts = [row.value.value async for page in execution.samples(Count).pages() for row in page]
        alarms = [row.value.text async for page in execution.samples(Alarm).pages() for row in page]
        self.assertEqual(counts, [1, 3, 4])
        self.assertEqual(alarms, ["Over Voltage", "Over Current"])
        self.assertEqual(await execution.records(Event).last(), Event(value=3))
        await cycle.seal()

    async def test_sampling_period_retains_state_then_closes_and_recreates_it(self) -> None:
        opened: list[Observer] = []
        closed: list[Observer] = []

        class Counter(Observer):
            streams = (Count,)

            def __init__(self) -> None:
                self.value = 0
                opened.append(self)

            async def sample(self, ctx: Context) -> Count:
                self.value += 1
                return Count(value=self.value)

            async def close(self) -> None:
                closed.append(self)

        class CounterPlugin(Plugin):
            version = "1.0.0"
            observers = (Counter,)

        # Open the Library Carrier.
        endpoint = await CounterPlugin()._activate()
        self.addAsyncCleanup(endpoint.stop)
        channel = insecure_channel(endpoint.address)
        self.addAsyncCleanup(channel.close)
        samples = channel.stream_stream(
            "/harmos.plugin.v1.Instance/Samples",
            request_serializer=InstanceSamplesRequest.SerializeToString,
            response_deserializer=InstanceSamplesResponse.FromString,
        )
        call = samples()
        self.addCleanup(call.cancel)
        await call.write(InstanceSamplesRequest(open={"stream": "counter.counter"}))
        await call.write(InstanceSamplesRequest(demand={"streams": ["counter.counter"]}))

        started = await call.read()
        assert isinstance(started, InstanceSamplesResponse) and started.HasField("demand")

        # Retain State Across Windows, Then Release and Reacquire Demand.
        columns = columns_type(Count._message(), "counter.counter")
        for sequence, expected in enumerate(([1, 2], [3, 4], [1, 2])):
            if sequence == 2:
                await call.write(InstanceSamplesRequest(demand={}))
                stopped = await call.read()
                assert isinstance(stopped, InstanceSamplesResponse) and stopped.HasField("demand")
                await call.write(InstanceSamplesRequest(demand={"streams": ["counter.counter"]}))
                started = await call.read()
                assert isinstance(started, InstanceSamplesResponse) and started.HasField("demand")
            await call.write(InstanceSamplesRequest(window={"start": {}, "period": {"seconds": 1}, "count": 2, "sequence": sequence}))
            response = await call.read()
            assert isinstance(response, InstanceSamplesResponse)
            self.assertEqual(list(getattr(columns.FromString(response.batch.columns), "value")), expected)
        self.assertEqual(len(opened), 2)
        self.assertEqual(closed, opened[:1])
        self.assertIsNot(opened[0], opened[1])

        # Completing the Carrier Releases the Final Period.
        await call.done_writing()
        await call.read()
        self.assertEqual(closed, opened)


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
