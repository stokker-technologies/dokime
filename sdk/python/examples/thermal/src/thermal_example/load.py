# ***
#
# dokime-rust-workspace
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Declare the Shared Thermal Load Streams"""

# === Imports === #

# Standard Library Imports

# isort: split

# Third Party Imports
from dokime_sdk import operations
from dokime_sdk.templates import Context, Materialization, Observer, Parameter, Parameters, TestTemplate, Window, materialize, step

# isort: split

# Local Imports
from thermal_example import sampling
from thermal_example.models import Counter

# Type Checking Imports


# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


CHANNELS = tuple(Counter.named(f"Channel {index:03}", identifier=f"channel_{index:03}") for index in range(128))


class Burst(Counter):
    label = "Single-Stream Ceiling"


class BurstObserver(Observer):
    streams = (Burst,)
    interval = 0.001
    interval_setting = "load_interval"

    async def sample(self, ctx: operations.Context, window: Window) -> dict[str, list[int]]:
        return sampling.counter(window)


class ThermalLoadParameters(Parameters):
    burst = Parameter.flag("Burst", default=False, required=False)


class ThermalLoadTestTemplate(TestTemplate):
    identifier = "load"
    label = "Thermal Load"
    parameters = ThermalLoadParameters
    observers = (*(sampling.sampled(channel) for channel in CHANNELS), BurstObserver)

    async def initialize(self, ctx: Context) -> None:
        await ctx.progress(0, 1, label="Hold")

    @materialize
    def select(self, case: Materialization, parameters: ThermalLoadParameters) -> None:
        case.streams = (Burst,) if parameters.burst else CHANNELS
        case.step("Hold", self.hold)

    @step("Hold", identifier="hold")
    async def hold(self, ctx: Context) -> None:
        await ctx.cancelled()


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
