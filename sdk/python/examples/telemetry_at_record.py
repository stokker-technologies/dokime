# SPDX-License-Identifier: Apache-2.0

"""Tracking Distance at Connections and Disconnections from One Status Record."""

# === Imports === #

# Standard Library Imports

# Third Party Imports
from dokime_sdk.templates import Document, Filter, FilterOperator, Histogram, Section, field

# Local Imports

# Type Checking Imports

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def tracking_document(stream: str, distance: str, status_record: str) -> Document:
    sampled = field(stream, distance).at(status_record)
    event = sampled.detail("event")
    disconnected = Histogram("Distance at Disconnection", x=sampled, filters=[Filter(event, FilterOperator.EQ, "disconnected")])
    connected = Histogram("Distance at Connection", x=sampled, filters=[Filter(event, FilterOperator.EQ, "connected")])
    events = Section("Connection Events", cards=[disconnected, connected])
    return Document("Tracking", sections=[events])


# === Private Functions === #

# === Entry Point === #
