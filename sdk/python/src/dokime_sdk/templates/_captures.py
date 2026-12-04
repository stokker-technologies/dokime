# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Captured Artifacts, Capture Gaps and the Backend Environment."""

# === Imports === #

# Standard Library Imports
from dataclasses import dataclass

# Third Party Imports

# Local Imports

# Type Checking Imports


# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


@dataclass(frozen=True)
class CapturedArtifact:
    artifact: str
    size_bytes: int


@dataclass(frozen=True)
class CaptureGap:
    path: str
    offset: int
    reason: str


@dataclass(frozen=True)
class Environment:
    backend_pid: int
    in_step: bool


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
