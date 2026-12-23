# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Write a Waveform From a Step Through the Real Product Host, and Read It Live, Plotted and Sealed."""

# === Imports === #

# Standard Library Imports
import asyncio
import time
import unittest
from datetime import UTC, datetime, timedelta
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
from typing import Any, Protocol, cast

# Third Party Imports
# Local Imports
from dokime_sdk import Client, Plugin, ResultStatus, Suite, operations
from dokime_sdk._generated.proto.host.v1.documents_pb2 import DocumentScope
from dokime_sdk._generated.proto.host.v1.evidence.records_pb2 import CapturedRecordSelection
from dokime_sdk._generated.proto.model.v1.evidence_pb2 import SEVERITY_WARNING, EvidenceScope, Window
from dokime_sdk.operations import OperationError, OperationPolicy, RetryPolicy
from dokime_sdk.templates import Context, Document, Field, Observer, Section, Stream, TestTemplate, TimeSeries, criterion, step

# Type Checking Imports

# === Public Exports === #

# === Constants === #

LONG = 100_000
# Beyond What a Float Holds Exactly.
PULSES = 2**62 + 1
START = datetime(2027, 1, 1, tzinfo=UTC)

# === Types === #

# === Classes === #


class Waveform(Stream):
    voltage: Field[float] = Field("Voltage", unit="V")
    clipped: Field[bool | None] = Field("Clipped", default=None)
    current: Field[float | None] = Field("Current", unit="A", default=None)


class Meter(Stream):
    pulses: Field[int] = Field("Pulses")


class Rail(Stream):
    voltage: Field[float] = Field("Rail Voltage", unit="V")


class Spare(Stream):
    """Listed Without an Observer, and No Step Writes It."""

    voltage: Field[float] = Field("Spare Voltage", unit="V")


class RailObserver(Observer):
    streams = (Rail,)
    interval = 0.05

    async def sample(self, ctx: operations.Context) -> Rail:
        return Rail(voltage=5.0)


class Scope(TestTemplate):
    """Its Only Stream Is Written by Its Steps, So No Plugin Is Ever Asked to Sample."""

    streams = (Waveform, Meter, Spare)
    execution_document = Document("Evidence", sections=[Section("Scope", cards=[TimeSeries(y=Waveform.voltage)])])

    @step("Acquire")
    async def acquire(self, ctx: Context) -> None:
        owner = cast(ScopePlugin, ctx.plugin)
        await ctx.sample(Waveform, [])
        try:
            await ctx.statistics(Waveform.voltage, step=self.acquire)
        except OperationError as error:
            owner.refused.append(str(error))
        await ctx.sample(Meter, [Meter(pulses=PULSES), Meter(pulses=PULSES + 2)], interval=1)
        owner.statistics.append(await ctx.statistics(Meter.pulses))
        owner.counts = [await ctx.samples(stream).count() for stream in (Waveform, Meter)]
        rows = [Waveform(voltage=1.0), Waveform(voltage=2.0, clipped=True), Waveform(voltage=6.0)]
        await ctx.sample(Waveform, rows, interval=0.001, start=START)
        owner.statistics.append(await ctx.statistics(Waveform.voltage))
        owner.entered.set()
        await owner.proceed.wait()

    @step("Repeat")
    async def repeat(self, ctx: Context) -> None:
        owner = cast(ScopePlugin, ctx.plugin)
        try:
            await ctx.sample(Waveform, [Waveform(voltage=1.0)] * 2)
        except ValueError as error:
            owner.refused.append(str(error))
        for uneven in ({"voltage": [1.0, 2.0], "clipped": [True], "current": [None] * 2}, {"voltage": [1.0]}):
            try:
                await ctx.sample(Waveform, uneven, interval=1)
            except ValueError as error:
                owner.refused.append(str(error))
        try:
            await ctx.sample(Waveform, [Waveform(voltage=0.0)], start=START)
        except OperationError as error:
            owner.refused.append(str(error))
        for value in (3.0, 4.0):
            await ctx.sample(
                Waveform, {"voltage": [value] * 100, "clipped": [None] * 100, "current": [None] * 100}, interval=timedelta(seconds=1)
            )

    @criterion("Every Row Is Read")
    async def complete(self, ctx: Context) -> bool:
        steps = [await ctx.samples(Waveform, step=step).count() for step in (self.acquire, self.repeat)]
        return steps == [3, 200] and await ctx.samples(Waveform).count() == 203


class Burst(TestTemplate):
    """An Observer Samples Beside a Step That Fails Its First Attempt."""

    observers = (RailObserver,)
    streams = (Waveform,)

    @step("Acquire", policy=OperationPolicy(retries=RetryPolicy(2, timedelta(milliseconds=1))), replay_safe=True)
    async def acquire(self, ctx: Context) -> None:
        owner = cast(ScopePlugin, ctx.plugin)
        try:
            await ctx.sample(Rail, [Rail(voltage=1.0)])
        except OperationError as error:
            owner.refused.append(str(error))
        # Three Columns of This Many Rows Take More Than One Message.
        values = [float(index) for index in range(LONG)]
        rows = {"voltage": values, "clipped": [index % 2 == 0 for index in range(LONG)], "current": values}
        started = time.perf_counter()
        await ctx.sample(Waveform, rows, interval=1e-6)
        owner.elapsed.append(time.perf_counter() - started)
        if len(owner.elapsed) == 1:
            raise OperationError("transient", code="scope_busy", message="The Scope Is Busy", action="Try Again")

    @criterion("Both Attempts Count")
    async def both(self, ctx: Context) -> bool:
        cast(ScopePlugin, ctx.plugin).statistics.append(await ctx.statistics(Waveform.voltage, step=self.acquire))
        return True


class ScopeSuite(Suite):
    templates = (Scope, Burst)


class ScopePlugin(Plugin):
    version = "1.0.0"
    suites = (ScopeSuite,)

    def __init__(self) -> None:
        super().__init__()
        self.entered, self.proceed = asyncio.Event(), asyncio.Event()
        self.refused: list[str] = []
        self.statistics: list[Any] = []
        self.counts: list[int] = []
        self.elapsed: list[float] = []


class Host(Protocol):
    @property
    def client(self) -> Client: ...


class HostFactory(Protocol):
    async def start(self, story: unittest.IsolatedAsyncioTestCase) -> Host: ...


class StepSamplesStory(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        specification = spec_from_file_location("step_samples_host", Path(__file__).resolve().parents[1] / "support/host.py")
        assert specification is not None and specification.loader is not None
        module = module_from_spec(specification)
        specification.loader.exec_module(module)
        self.client = (await cast(HostFactory, module.Host).start(self)).client
        self.plugin = ScopePlugin()
        await self.client.plugins.register(self.plugin)

    async def test_a_steps_rows_are_read_live_plotted_and_sealed(self) -> None:
        cycle = await self.client.cycle(label="Step Samples")
        execution = await cycle.execution((await self.client.cases.create(Scope))[0])
        await execution.start()
        # A Hang Guard: a Step That Fails Before It Says So Would Leave This Waiting Forever.
        await asyncio.wait_for(self.plugin.entered.wait(), 60)

        # Follow the First Call's Rows While Its Step Still Runs, Then Let the Second Step Write More.
        live = execution.samples(Waveform).follow()
        rows = [await anext(live) for _ in range(3)]
        self.assertEqual([row.value for row in rows], [Waveform(voltage=1.0), Waveform(voltage=2.0, clipped=True), Waveform(voltage=6.0)])
        # While the Run Is Open, Whole Numbers Read Exactly, and a Stream Without Samples Counts None.
        pulses, voltage = self.plugin.statistics
        self.assertEqual((pulses.min, pulses.last, pulses.sum), (PULSES, PULSES + 2, 2 * PULSES + 2))
        self.assertEqual((voltage.count, voltage.max), (3, 6.0))
        self.assertEqual(self.plugin.counts, [0, 2])
        self.assertIn("voltage Has No Values in Step acquire", self.plugin.refused.pop(0))
        self.plugin.proceed.set()
        self.assertEqual((await anext(live)).value.voltage, 3.0)
        await live.aclose()
        async for _ in execution.watch():
            pass
        self.assertIn("Give a Positive interval", self.plugin.refused[0])
        self.assertIn("voltage Has 2, clipped Has 1", self.plugin.refused[1])
        self.assertIn("Give One Array for Each of voltage, clipped, current", self.plugin.refused[2])
        self.assertIn("Start at or After Its Last Sample, at 2027-01-01T00:00:00.002Z, Not at 2027-01-01T00:00:00Z", self.plugin.refused[3])

        # Without a Start, a Second Call Follows the First by One Interval Instead of Overlapping It.
        self.assertEqual((await execution.seal()).status, ResultStatus.PASSED)
        sealed = await execution.samples(Waveform).collect()
        self.assertEqual(len(sealed), 203)
        times = [row.timestamp_ns for row in sealed]
        self.assertEqual([at - times[0] for at in times[:3]], [0, 1_000_000, 2_000_000])
        self.assertEqual(times[0], int(START.timestamp()) * 1_000_000_000)
        self.assertEqual({later - earlier for earlier, later in zip(times[3:], times[4:])}, {1_000_000_000})

        # The One Stream Nobody Wrote Leaves a Warning, and the Verdict Stands.
        selection = CapturedRecordSelection(scope=EvidenceScope(execution_id=execution.identifier))
        logged = await self.client._transport.evidence.records.list("dokime.log", [], Window(), selection, False)
        (warning,) = logged.records
        self.assertEqual(warning.severity, SEVERITY_WARNING)
        self.assertIn(".spare Has No Samples: No Step Wrote to It and No Observer Feeds It", warning.message)

        # The Document's Plot Reads the Same Rows.
        scope = DocumentScope(cycle_id=cycle.identifier, execution_id=execution.identifier)
        frames = await self.client._transport.documents.get(scope, False, [], "", 0, 0)
        plots = [
            frame.frame.binding.result.plot.request
            for frame in frames.frames
            if frame.frame.WhichOneof("kind") == "binding" and frame.frame.binding.result.WhichOneof("kind") == "plot"
        ]
        rendered = await self.client._transport.plots.snapshots.list(plots)
        self.assertEqual([envelope.payload.frame.point_count for envelope in rendered.envelopes], [203])

    async def test_a_long_call_beside_an_observer_keeps_every_attempts_rows(self) -> None:
        cycle = await self.client.cycle(label="Long Samples")
        execution = await cycle.execution((await self.client.cases.create(Burst))[0])
        await execution.start()
        async for _ in execution.watch():
            pass
        self.assertIn("Leave It Without an Observer", self.plugin.refused[0])
        (statistics,) = self.plugin.statistics
        self.assertEqual((statistics.count, statistics.min, statistics.max), (2 * LONG, 0.0, LONG - 1))
        rows = [row async for page in execution.samples(Waveform).pages() for row in page]
        for attempt in (rows[:LONG], rows[LONG:]):
            times = [row.timestamp_ns for row in attempt]
            self.assertEqual({later - earlier for earlier, later in zip(times, times[1:])}, {1_000})
        print(f"\nSampled {LONG} Rows per Call in {', '.join(f'{elapsed * 1000:.0f} ms' for elapsed in self.plugin.elapsed)}")


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
