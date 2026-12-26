# SPDX-License-Identifier: Apache-2.0

"""Tracking Distance at Connections and Disconnections from One Status Record."""

# === Imports === #

# Standard Library Imports

# Third Party Imports
from dokime_sdk.templates import Document, Field, Histogram, Record, Section, Stream

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Position(Stream):
    distance: Field[float] = Field("Distance to Access Point", unit="m")


class LinkChange(Record):
    event: Field[str] = Field("Event")


# === Public Functions === #


def tracking_document() -> Document:
    distance = Position.distance.at(LinkChange, within=0.5)
    disconnected = Histogram("Distance at Disconnection", y=distance, filters=[LinkChange.event == "disconnected"])
    connected = Histogram("Distance at Connection", y=distance, filters=[LinkChange.event == "connected"])
    events = Section("Connection Events", cards=[disconnected, connected])
    return Document("Tracking", sections=[events])


# === Private Functions === #

# === Entry Point === #
