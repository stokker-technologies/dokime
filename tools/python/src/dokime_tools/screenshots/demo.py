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
import sys
import time
from pathlib import Path
from types import ModuleType, SimpleNamespace

# Third Party Imports
from dokime_sdk import Plugin, Suite, operations
from dokime_sdk.templates import (
    Context,
    Contour,
    Document,
    Field,
    FrequencySeries,
    HeatStrip,
    Observer,
    Parameter,
    Prompt,
    Section,
    Stream,
    TestTemplate,
    TimeSeries,
    Trace,
    TraceAxis,
    Window,
    step,
)

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

AMBIENT_C = 23.0
CHARGE_S = 16.0
METER_S = 0.01
ACCELEROMETER_S = 0.005
MODULES = "ABCD"
CELLS = 10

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


class Charger(Suite):
    templates = [DriveUnit, SinglePhase]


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
