# ***
#
# dokime-rust-workspace
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Compose the Thermal Counter Observers"""

# === Imports === #

# Standard Library Imports

# isort: split

# Third Party Imports
from dokime_sdk.operations import Context
from dokime_sdk.templates import Observer, Window

# isort: split

# Local Imports
from thermal_example.models import Counter

# Type Checking Imports


# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def counter(window: Window) -> dict[str, list[int]]:
    return {"value": [1_152_921_504_606_847_975] * window.count}


def sampled(stream: type[Counter]) -> type[Observer]:
    """The Observer of One Counter Among Several Alike."""

    class CounterObserver(Observer):
        streams = (stream,)
        interval = 0.001

        async def sample(self, ctx: Context, window: Window) -> dict[str, list[int]]:
            return counter(window)

    return CounterObserver


# === Private Functions === #

# === Entry Point === #
