# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""The Demo Bench in the Screenshots: the README's Own Thermal Soak and a Simulated Charger."""

# === Imports === #

# Standard Library Imports
import math
import random
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from types import ModuleType, SimpleNamespace

# Third Party Imports
from dokime_sdk import Plugin, Suite, TraceabilityEntry, operations
from dokime_sdk.templates import (
    Check,
    Context,
    Contour,
    Document,
    Field,
    FrequencySeries,
    HeatStrip,
    Observer,
    Parameter,
    Parameters,
    Prompt,
    Record,
    Section,
    Stream,
    TestTemplate,
    TimeSeries,
    Trace,
    TraceAxis,
    Window,
    criterion,
    step,
)

# Local Imports
from ..process import spawn_flags

# Type Checking Imports

# === Public Exports === #

# === Constants === #

AMBIENT_C = 23.0
CHARGE_S = 16.0
METER_S = 0.01
ACCELEROMETER_S = 0.005
MODULES = "ABCD"
CELLS = 10
SETPOINT_V = 12.0
RIPPLE_LIMIT_MV = 50.0

# === Types === #

# === Classes === #


class Chamber:
    """A Part That Approaches Its Target as in a Climate Chamber."""

    def __init__(self) -> None:
        self.cooled()

    @property
    def target(self) -> float:
        return self._target

    @target.setter
    def target(self, value: float) -> None:
        self._target, self._since = value, time.monotonic()

    def cooled(self) -> None:
        self.target = AMBIENT_C

    async def cool(self) -> None:
        self.cooled()

    def read(self) -> float:
        rise = 1 - math.exp(-(time.monotonic() - self._since) / 3.6)
        return AMBIENT_C + (self._target - AMBIENT_C) * rise + random.gauss(0, 0.15)


class Charge(Stream):
    current: Field[float] = Field("Current", unit="A")
    voltage: Field[float] = Field("Voltage", unit="V")


class Vibration(Stream):
    acceleration: Field[float] = Field("Vibration", unit="g")


class Efficiency(Stream):
    speed: Field[float] = Field("Speed", unit="rpm")
    torque: Field[float] = Field("Torque", unit="Nm")
    efficiency: Field[float] = Field("Efficiency", unit="%")


class Cells(Stream):
    module: Field[str] = Field("Module")
    cell: Field[int] = Field("Cell")
    temperature: Field[float] = Field("Temperature", unit="°C")


class Meter(Observer):
    streams = (Charge,)
    interval = METER_S

    def __init__(self) -> None:
        self.elapsed = 0.0

    async def sample(self, ctx: operations.Context, window: Window) -> dict[str, list[float]]:
        times = [self.elapsed + index * METER_S for index in range(window.count)]
        self.elapsed += window.count * METER_S
        # Constant Current Until the Knee at Seven Seconds, Then Constant Voltage.
        current = [120.0 if at < 7 else 2 + 118 * math.exp(-(at - 7) / 2.4) for at in times]
        return {
            "current": [value + random.gauss(0, 0.5) for value in current],
            "voltage": [398 - 57 * math.exp(-at / 2.6) for at in times],
        }


class Accelerometer(Observer):
    streams = (Vibration,)
    interval = ACCELEROMETER_S

    def __init__(self) -> None:
        self.elapsed = 0.0

    async def sample(self, ctx: operations.Context, window: Window) -> dict[str, list[float]]:
        times = [self.elapsed + index * ACCELEROMETER_S for index in range(window.count)]
        self.elapsed += window.count * ACCELEROMETER_S
        tones = ((23, 1.0), (46, 0.45), (69, 0.25))
        wave = [sum(size * math.sin(math.tau * hertz * at) for hertz, size in tones) for at in times]
        return {"acceleration": [value + random.gauss(0, 0.1) for value in wave]}


class Inspection(Prompt):
    label = "Inspect Powered Charger"
    description = "Check that the status indicator is steady and no fault is shown, then record your observation."

    note: Parameter[str] = Parameter("Operator Note")
    passed: Parameter[bool] = Parameter("Charger Inspection Passed")


plots = [
    TimeSeries("Charge", y=[Trace(Charge.current), Trace(Charge.voltage, axis=TraceAxis.RIGHT)]),
    HeatStrip("Cell Temperature", y=[Cells.temperature], cells=Cells.cell, facet=Cells.module),
    Contour("Motor Efficiency", x=Efficiency.speed, y=[Trace(Efficiency.torque, z=Efficiency.efficiency)]),
    FrequencySeries("Vibration Spectrum", y=[Vibration.acceleration]),
]


class DriveUnit(TestTemplate):
    label = "Drive Unit"
    observers = (Meter, Accelerometer)
    streams = (Cells, Efficiency)
    execution_document = Document("Drive Unit", sections=[Section("Bench", cards=plots)])

    @step("Charge")
    async def charge(self, ctx: Context) -> None:
        # One Moment for All Cells Makes Them One Frame.
        measured = await ctx.now()
        for row in cells():
            await ctx.sample(Cells, [row], start=measured)
        await ctx.sample(Efficiency, efficiency(), interval=0.0001)
        await ctx.sleep(CHARGE_S)


class SinglePhase(TestTemplate):
    label = "Single Phase"

    @step("Inspect")
    async def inspect(self, ctx: Context) -> None:
        await ctx.prompt(Inspection(note="Indicator steady, no fault shown"))


class Load(Parameters):
    supply: Parameter[str] = Parameter("Supply", default="230 V, 50 Hz", choices=["230 V, 50 Hz", "120 V, 60 Hz"])
    current: Parameter[float] = Parameter("Load Current", unit="A", sweep=[10.0, 20.0, 40.0], min=0, max=60)
    dwell: Parameter[float] = Parameter("Dwell per Point", unit="s", default=0.2, min=0.1, max=60)
    fan: Parameter[bool] = Parameter("Fan Running", default=True)


class LoadPoint(Record):
    """One Settled Reading at One Load."""

    load: Field[float] = Field("Load", unit="A")
    voltage: Field[float] = Field("Output", unit="V")
    ripple: Field[float] = Field("Ripple", unit="mV")
    efficiency: Field[float] = Field("Efficiency", unit="%")


class LoadRegulation(TestTemplate):
    """Steps the load up to its target and checks that the output stays regulated and quiet."""

    label = "Load Regulation"
    parameters: Load
    records = (LoadPoint,)

    async def initialize(self, ctx: Context) -> None:
        for entry in unit():
            await ctx.traceability(entry)

    @step("Settle Supply")
    async def settle(self, ctx: Context) -> None:
        await ctx.sleep(self.parameters.dwell)

    @step("Sweep Load")
    async def sweep(self, ctx: Context) -> None:
        self.points = [point(self.parameters.current * share / 4) for share in range(1, 5)]
        for reading in self.points:
            await ctx.sleep(self.parameters.dwell)
            await ctx.record(reading)

    @step("Capture Ripple")
    async def capture(self, ctx: Context) -> None:
        for row in self.points:
            await ctx.artifact(f"scope/ripple-{row.load:g}a.png", scope(row.ripple), caption=f"Output Ripple at {row.load:g} A")
        rows = [f"{row.load},{row.voltage:.3f},{row.ripple:.1f},{row.efficiency:.1f}" for row in self.points]
        await ctx.artifact(
            "load-points.csv", "\n".join(["load_a,output_v,ripple_mv,efficiency_pct", *rows]).encode(), caption="Load Points"
        )
        await ctx.artifact("load/settings.json", b'{"mode": "CC", "slew_a_per_us": 0.5}\n', caption="Electronic Load Settings")
        await ctx.note(f"Ripple probe on the output connector, 20 MHz bandwidth limit. Fan {'on' if self.parameters.fan else 'off'}.")

    @criterion("Output Regulated")
    async def regulated(self, ctx: Context) -> Check:
        return Check("Lowest Output", min(row.voltage for row in self.points), min=11.88, max=12.12, unit="V")

    @criterion("Ripple Within Limit")
    async def quiet(self, ctx: Context) -> Check:
        return Check("Highest Ripple", max(row.ripple for row in self.points), max=RIPPLE_LIMIT_MV, unit="mV")

    @criterion("Efficient at Full Load")
    async def efficient(self, ctx: Context) -> Check:
        return Check("Efficiency", self.points[-1].efficiency, min=92, unit="%")


class Charger(Suite):
    templates = [DriveUnit, SinglePhase, LoadRegulation]


class ChargerBench(Plugin):
    version = "1.0.0"
    suites = [Charger]


# === Public Functions === #


def cells() -> list[Cells]:
    """The Warmest Cells Sit in the Middle of Each Module."""
    rows = []
    for index, module in enumerate(MODULES):
        for cell in range(CELLS):
            warmth = math.exp(-(((cell - 5) / 3) ** 2)) * (9, 8, 6, 8)[index]
            rows.append(Cells(module=module, cell=cell + 1, temperature=30 + warmth + (index == 1) * 2 + random.gauss(0, 0.4)))
    return rows


def efficiency() -> list[Efficiency]:
    """Operating Points Across a Motor's Torque and Speed Envelope."""
    rows = []
    while len(rows) < 6000:
        speed, torque = random.uniform(200, 8000), random.uniform(5, 300)
        if torque > min(300, 300 * 3600 / speed):
            continue
        loss = 5 * ((speed - 4200) / 3800) ** 2 + 5 * ((torque - 130) / 150) ** 2 + 500 / speed
        rows.append(Efficiency(speed=speed, torque=torque, efficiency=96.5 - loss))
    return rows


def point(load: float) -> LoadPoint:
    """A Reading Whose Ripple Crosses Its Limit Only at the Highest Load."""
    return LoadPoint(load=load, voltage=SETPOINT_V - 0.0016 * load, ripple=11 + 0.028 * load**2, efficiency=95.8 - 60 / (load + 12))


def unit() -> list[TraceabilityEntry]:
    return [
        TraceabilityEntry("Serial Number", "CH-0042", identifier="serial", section="Charger"),
        TraceabilityEntry("Hardware Revision", "B", identifier="hardware", section="Charger"),
        TraceabilityEntry("Firmware", "1.4.2", identifier="firmware", section="Charger", source="Read From Unit"),
        TraceabilityEntry("Electronic Load", "EL-9080", identifier="load", section="Instruments"),
        TraceabilityEntry("Oscilloscope", "MSO-4", identifier="scope", section="Instruments"),
    ]


def scope(ripple: float) -> bytes:
    """An Oscilloscope's Screen Showing the Output Ripple."""
    width, height = 960, 540
    grid = [f"line {x},0 {x},{height}" for x in range(0, width, 96)] + [f"line 0,{y} {width},{y}" for y in range(0, height, 90)]
    trace = " ".join(f"{x},{height / 2 - ripple * 2.4 * (2 * abs((x / 120) % 1 - 0.5) - 0.5):.1f}" for x in range(0, width, 2))
    with tempfile.TemporaryDirectory(prefix="dokime-scope-") as folder:
        target = Path(folder) / "ripple.png"
        command = ["convert", "-size", f"{width}x{height}", "xc:#0c1118", "-fill", "none", "-stroke", "#263241", "-draw", " ".join(grid)]
        command += ["-stroke", "#f5c542", "-strokewidth", "3", "-draw", f"polyline {trace}", f"PNG8:{target}"]
        subprocess.run(command, check=True, stdin=subprocess.DEVNULL, creationflags=spawn_flags())
        return target.read_bytes()


def readme(directory: Path) -> ModuleType:
    """Run the README's Test as Its `thermal` Module, So the Pictures Always Show the Code Beside Them."""
    text = (directory / "README.md").read_text(encoding="utf-8")
    blocks = re.findall(r"```python\n(.*?)```", text, re.DOTALL)
    source = next(block for block in blocks if "class ThermalSoak(" in block)
    sys.modules["chamber"] = SimpleNamespace(chamber=Chamber())  # ty: ignore[invalid-assignment]
    module = ModuleType("thermal")
    sys.modules["thermal"] = module
    exec(compile(source, "README.md", "exec"), vars(module))
    return module


# === Private Functions === #

# === Entry Point === #
