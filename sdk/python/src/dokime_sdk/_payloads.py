# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Plain and Structured Payloads at the Protobuf Boundary."""

# === Imports === #

# Standard Library Imports

# Third Party Imports
from harmos import plugin

# Local Imports

# Type Checking Imports


# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class Model(plugin.Model, package="dokime.user"):
    """An Operation Payload Whose Fields Become Protobuf Fields in Declaration Order, Like the Rust Message Derive."""


class Request[R: Model | None](plugin.Request[R], Model, package="dokime.user"):
    """An Operation Request Answered by the `R` Model; `Request[None]` Answers With No Payload."""


# === Public Functions === #


# === Private Functions === #

# === Entry Point === #
