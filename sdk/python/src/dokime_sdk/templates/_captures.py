# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***


"""Captures of Source Files Into Execution Artifacts, Their Results and the Backend Environment."""

# === Imports === #

# Standard Library Imports
from collections.abc import Iterable
from dataclasses import dataclass
from typing import Self

# Third Party Imports
import harmos

# Local Imports
from .. import _logs
from .._generated.proto.model.v1.files_pb2 import CapturedArtifact as CapturedArtifactMessage
from .._generated.proto.model.v1.files_pb2 import CaptureGap as CaptureGapMessage
from .._generated.proto.model.v1.files_pb2 import CaptureGapReason

# Type Checking Imports


# === Public Exports === #

Source = harmos.Source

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
class CaptureResult:
    artifacts: tuple[CapturedArtifact, ...]
    gaps: tuple[CaptureGap, ...]

    @classmethod
    def _from_wire(cls, artifacts: Iterable[CapturedArtifactMessage], gaps: Iterable[CaptureGapMessage] = ()) -> Self:
        reasons = {number: name.removeprefix("CAPTURE_GAP_REASON_").title() for name, number in CaptureGapReason.items()}
        return cls(
            tuple(CapturedArtifact(item.artifact, item.size_bytes) for item in artifacts),
            tuple(CaptureGap(item.path, item.offset, reasons.get(item.reason, "Unspecified")) for item in gaps),
        )


class Capture:
    """A Running Stream or Mirror; Any Later Handler of the Execution Stops It, Otherwise the Execution's End Does."""

    def __init__(self, capture_id: int) -> None:
        self._capture_id = capture_id

    async def stop(self) -> CaptureResult:
        reply = await _logs.host().files.captures.stop(self._capture_id)
        return CaptureResult._from_wire(reply.artifacts, reply.gaps)


@dataclass(frozen=True)
class Environment:
    backend_pid: int
    in_step: bool


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
