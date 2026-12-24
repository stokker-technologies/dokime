# ***
#
# Thermal Example
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Row Schemas Shared by the Thermal Fixture and Client."""

# === Imports === #

# Standard Library Imports

# Third Party Imports
from dokime_sdk.templates import Field, Record, Stream, UInt64

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


# The Same Messages as the Rust Example, So Both Languages Declare One Row Shape.
class Temperature(Stream, package="thermal"):
    celsius: Field[float] = Field("Temperature", unit="°C")


class Counter(Stream, package="thermal"):
    label = "Exact Counter"

    value: Field[UInt64] = Field("Count")


# What the Chamber Controller Logged While It Ramped, Read Back at Once.
class RampProfile(Stream, package="thermal"):
    setpoint: Field[float] = Field("Setpoint", unit="°C")
    heater: Field[bool | None] = Field("Heater On", default=None)


class Door(Record, package="thermal"):
    label = "Door Check"

    closed: Field[bool] = Field("Door Closed")


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
