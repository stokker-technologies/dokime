# SPDX-License-Identifier: Apache-2.0

"""The Thermal Soak in the README's Pictures, With a Simulated Chamber.

Serve it to a running Dokime: `DOKIME_REMOTE=http://127.0.0.1:7000 python thermal_soak.py`.
"""

# === Imports === #

# Standard Library Imports
import asyncio
import math
import random
import time

# Third Party Imports
from dokime_sdk import Plugin, Suite, operations
from dokime_sdk.templates import (
    Check,
    Context,
    Document,
    Field,
    Observer,
    Parameter,
    Parameters,
    ReferenceLine,
    Section,
    Stream,
    TestTemplate,
    TimeSeries,
    criterion,
    step,
)

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

AMBIENT = 23.0
LIMIT = 95.0

# === Types === #

# === Classes === #


class Chamber:
    """A Part That Approaches Its Target as in a Climate Chamber."""

    def __init__(self) -> None:
        self.heat(AMBIENT)

    def heat(self, target: float) -> None:
        self._target, self._since = target, time.monotonic()

    def read(self) -> float:
        rise = 1 - math.exp(-(time.monotonic() - self._since) / 3.6)
        return AMBIENT + (self._target - AMBIENT) * rise + random.gauss(0, 0.15)


chamber = Chamber()


class Temperature(Stream):
    part: Field[float] = Field("Part", unit="°C")


class Thermocouple(Observer):
    streams = (Temperature,)
    interval = 0.1

    async def sample(self, ctx: operations.Context) -> Temperature:
        return Temperature(part=chamber.read())


class Soak(Parameters):
    target: Parameter[float] = Parameter("Target", unit="°C", sweep=[60.0, 85.0, 105.0])


limit = ReferenceLine(LIMIT, label="Limit")
plot = TimeSeries("Part Temperature", y=[Temperature.part], reference_lines=[limit])
report = Document("Thermal Soak", sections=[Section("Chamber", cards=[plot])])


class ThermalSoak(TestTemplate):
    parameters: Soak
    observers = (Thermocouple,)
    execution_document = report
    cycle_document = report

    @step("Soak")
    async def soak(self, ctx: Context) -> None:
        chamber.heat(self.parameters.target)
        await ctx.sleep(25)

    @step("Inspect")
    async def inspect(self, ctx: Context) -> None:
        self.answer = await ctx.prompt("Is the enclosure intact?", choices=["Yes", "No"])

    @criterion("Stays Below Limit")
    async def below_limit(self, ctx: Context) -> Check:
        part = await ctx.statistics(Temperature.part, step=self.soak)
        return Check("Highest Temperature", part.max, max=LIMIT, unit="°C")

    @criterion("Enclosure Intact")
    async def intact(self, ctx: Context) -> bool:
        return self.answer == "Yes"

    async def cleanup(self, ctx: Context) -> None:
        chamber.heat(AMBIENT)


class Climate(Suite):
    templates = [ThermalSoak]


class Bench(Plugin):
    version = "1.0.0"
    suites = [Climate]


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    asyncio.run(Bench().serve())
