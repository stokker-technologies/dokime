# SPDX-License-Identifier: Apache-2.0

"""Read the Selected Project in an Execution."""

# === Imports === #

import asyncio
import os
from datetime import timedelta
from pathlib import Path

# isort: split

# Third Party Imports
from dokime_sdk import Plugin, Suite, operations
from dokime_sdk.operations import Setting, Settings
from dokime_sdk.templates import (
    BinaryObserver,
    Capture,
    CaptureResult,
    Context,
    Field,
    Parameter,
    Parameters,
    Prompt,
    Record,
    Source,
    Stream,
    TestTemplate,
    TextObserver,
    step,
)

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

DEVICE = os.environ.get("DOKIME_CAPTURE_DEVICE", "/")
PAUSE = 0.02

# === Types === #

# === Classes === #


class Device(Parameters):
    root: Parameter[str] = Parameter("Root Folder", default="")
    reports: Parameter[str] = Parameter("Reports Folder", default="")


class Captured(Record, package="capture"):
    files: Field[int] = Field("Files")
    bytes: Field[int] = Field("Bytes", unit="B")
    gaps: Field[int] = Field("Gaps")


class Inspection(Prompt):
    """What the Operator Finds at the Charger."""

    label = "Charger Inspection"
    note: Parameter[str] = Parameter("Note", default="")
    supply: Parameter[float] = Parameter("Supply Voltage", unit="V", min=0)
    passed: Parameter[bool] = Parameter("Passed", default=False)


class Inspected(Record, package="capture"):
    note: Field[str] = Field("Note")
    supply: Field[float | None] = Field("Supply Voltage", unit="V")
    passed: Field[bool] = Field("Passed")


class Trace(Stream, package="capture"):
    bytes: Field[int] = Field("New Bytes", unit="B")


class DeviceLogObserver(TextObserver):
    interval = PAUSE
    source = Source.plugin(DEVICE, include=("device.log",))
    patterns = {"error": r"ERROR (?P<code>\d+)(?: (?P<detail>\w+))?"}


class TraceObserver(BinaryObserver):
    """Counts the Bytes the Device Trace Gained."""

    streams = (Trace,)
    interval = PAUSE
    source = Source.plugin(f"{DEVICE}/nested/trace.bin")

    async def sample(self, ctx: operations.Context, data: bytes) -> Trace:
        return Trace(bytes=len(data))


class DeviceTemplate(TestTemplate):
    parameters: Device
    records = (Captured, Inspected)

    async def record(self, ctx: Context, result: CaptureResult) -> None:
        written = sum(artifact.size_bytes for artifact in result.artifacts)
        await ctx.record(Captured(files=len(result.artifacts), bytes=written, gaps=len(result.gaps)))


class Copy(DeviceTemplate):
    identifier = "copy"

    @step("Copy")
    async def copy(self, ctx: Context) -> None:
        await self.record(ctx, await ctx.copy(Source.plugin(self.parameters.root, include=("**",)), "device"))


class Window(DeviceTemplate):
    identifier = "window"
    capture: Capture

    @step("Start")
    async def start(self, ctx: Context) -> None:
        logs = Source.plugin(self.parameters.root, include=("*.log",))
        self.capture = await ctx.stream(logs, "window", interval_setting="capture_interval")

    @step("Produce")
    async def produce(self, ctx: Context) -> None:
        # The Device Appends to Its Existing Log and Creates a New One Inside the Window.
        append(Path(self.parameters.root) / "device.log", b"late\n")
        append(Path(self.parameters.root) / "fresh.log", b"fresh\n")

    @step("Stop")
    async def stop(self, ctx: Context) -> None:
        await self.record(ctx, await self.capture.stop())


class Mirror(DeviceTemplate):
    identifier = "mirror"
    capture: Capture

    @step("Start")
    async def start(self, ctx: Context) -> None:
        # Only the Initial Pass and the Final Pass at Stop Run Within the Hour.
        newest = Source.plugin(self.parameters.reports, include=("*.txt",)).newest()
        self.capture = await ctx.mirror(newest, "mirror", interval=3600)

    @step("Rewrite")
    async def rewrite(self, ctx: Context) -> None:
        (Path(self.parameters.reports) / "b.txt").write_bytes(b"b22\n")

    @step("Stop")
    async def stop(self, ctx: Context) -> None:
        await self.record(ctx, await self.capture.stop())


class Watch(DeviceTemplate):
    identifier = "watch"
    observers = (DeviceLogObserver, TraceObserver)

    @step("Watch")
    async def watch(self, ctx: Context) -> None:
        # Each Observer's Follow Starts at Its File's End on Its First Sample, So the Device Writes Only After One.
        while not (await ctx.samples(DeviceLogObserver.streams[0]).count() and await ctx.samples(Trace).count()):
            await ctx.sleep(PAUSE)
        append(Path(self.parameters.root) / "device.log", b"ERROR 42\nINFO ready\n")
        append(Path(self.parameters.root) / "nested/trace.bin", bytes([3, 4, 5, 6]))
        while not await ctx.records(DeviceLogObserver.matches).count() or (await ctx.statistics(Trace.bytes)).sum < 4:
            await ctx.sleep(PAUSE)


class Inspect(DeviceTemplate):
    identifier = "inspect"

    @step("Inspect")
    async def inspect(self, ctx: Context) -> None:
        found = await ctx.prompt(Inspection(note="Cable 2"), description="Look at the Indicator")
        await ctx.note(f"{found.note} Inspected")
        await ctx.artifact("scope/burst.txt", b"burst\n", caption="Load Step at 5 A")
        await ctx.record(Inspected(note=found.note, supply=found.supply, passed=found.passed))


class CaptureSuite(Suite):
    identifier = "capture"
    templates = (Copy, Window, Mirror, Watch, Inspect)


class CaptureSettings(Settings):
    capture_interval: timedelta = Setting.duration("Capture Interval", default=timedelta(milliseconds=50))


class CapturePlugin(Plugin):
    identifier = "capture"
    version = "1.0.0"
    suites = (CaptureSuite,)
    settings = (CaptureSettings,)


# === Public Functions === #

# === Private Functions === #


def append(path: Path, data: bytes) -> None:
    with path.open("ab") as file:
        file.write(data)


# === Entry Point === #

if __name__ == "__main__":
    asyncio.run(CapturePlugin().serve())
