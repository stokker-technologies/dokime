# ***
#
# Thermal Example
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""The Shared Thermal Procedure with Local Declarations."""

# === Imports === #

# Standard Library Imports
import asyncio
import logging
from datetime import timedelta

# isort: split

# Third Party Imports
from dokime_sdk import Plugin, Suite, operations
from dokime_sdk.operations import OperationPolicy, Request, RetryPolicy, Setting, Settings, Visibility, operation
from dokime_sdk.templates import Check, Context, Observer, Parameter, Parameters, TestTemplate, Window, criterion, step

# isort: split

# Local Imports
from thermal_example import sampling
from thermal_example.load import ThermalLoadTestTemplate
from thermal_example.models import Counter, Door, RampProfile, Temperature

# Type Checking Imports

# === Public Exports === #

# === Constants === #

log = logging.getLogger(__name__)


# === Types === #

# === Classes === #


# The Same Message as the Rust Example, So Both Languages Answer One Echo Contract.
class Echo(Request["Echo"], package="thermal"):
    value: bytes


class CounterObserver(Observer):
    streams = (Counter,)
    interval = 0.001

    async def sample(self, ctx: operations.Context, window: Window) -> dict[str, list[int]]:
        return sampling.counter(window)


class TemperatureObserver(Observer):
    streams = (Temperature,)
    interval = 1.0

    def __init__(self) -> None:
        self.temperature_celsius = 23.0

    async def sample(self, ctx: operations.Context) -> Temperature:
        # Approach the Chamber Target on Each Granted Sample.
        self.temperature_celsius += (84.0 - self.temperature_celsius) * 0.25
        return Temperature(celsius=self.temperature_celsius)


class ThermalCycleParameters(Parameters):
    limit: Parameter[float] = Parameter("Temperature Limit", unit="°C", default=85.0)


class ThermalCycleTestTemplate(TestTemplate):
    identifier = "cycle"
    label = "Thermal Cycle"
    parameters: ThermalCycleParameters
    observers = (TemperatureObserver, CounterObserver)
    streams = (RampProfile,)
    records = (Door,)

    async def initialize(self, ctx: Context) -> None:
        self.target_celsius = self.parameters.limit
        log.info("Initialized")

    @step(
        "Ramp to Target",
        identifier="ramp",
        policy=OperationPolicy(retries=RetryPolicy(3, timedelta(milliseconds=100))),
        replay_safe=True,
    )
    async def ramp(self, ctx: Context) -> None:
        logged = [RampProfile(setpoint=25.0, heater=True), RampProfile(setpoint=60.0, heater=True), RampProfile(setpoint=84.0)]
        await ctx.sample(RampProfile, logged, interval=1.0)
        await ctx.progress(1, 2, label="Ramp to Target")

    @step("Hold", identifier="hold", repeatable=True)
    async def hold(self, ctx: Context) -> None:
        answer = await ctx.prompt("Is the Door Closed?", choices=["Yes", "No"])
        await ctx.record(Door(closed=answer == "Yes"))
        await ctx.sleep(2.5)
        await ctx.progress(2, 2, label="Hold")

    # A 1 kHz Stream Answers Each Host Window at Once.

    @criterion("Temperature Within Limit", identifier="within_limit")
    async def within_limit(self, ctx: Context) -> list[Check]:
        # The Host Settles Every Stream Before Criteria, While a Step's Last Samples May Still Be on Their Way When It Ends.
        stats = await ctx.statistics(Temperature.celsius)
        door = await ctx.records(Door, step=self.hold).last()
        return [
            Check("Peak Temperature", stats.max, max=self.target_celsius, unit="°C"),
            Check("Door Closed", door.closed, equals=True),
        ]

    async def cleanup(self, ctx: Context) -> None:
        log.info("Cleaned Up")


class ThermalSuite(Suite):
    templates = [ThermalCycleTestTemplate, ThermalLoadTestTemplate]


@operation("thermal.echo", visibility=Visibility.PUBLIC)
async def echo(ctx: operations.Context, request: Echo) -> Echo:
    return request


class ThermalSettings(Settings):
    load_interval: timedelta = Setting.duration("Load Interval", default=timedelta(milliseconds=1))


class ThermalPlugin(Plugin):
    version = "1.0.0"
    suites = [ThermalSuite]
    operations = [echo]
    settings = (ThermalSettings,)


# === Public Functions === #


async def main() -> None:
    plugin = ThermalPlugin()
    await plugin.serve()


# === Private Functions === #

# === Entry Point === #

if __name__ == "__main__":
    asyncio.run(main())
