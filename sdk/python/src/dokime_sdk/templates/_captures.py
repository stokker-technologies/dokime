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
from dataclasses import dataclass
from enum import IntEnum
from typing import Self

# Third Party Imports
import harmos

# Local Imports
from .. import _logs
from .._generated.proto.host.v1.files.captures_pb2 import CapturesCopyResponse, CapturesStopResponse
from .._generated.proto.model.v1.files_pb2 import CaptureGapReason as CaptureGapReasonMessage

# Type Checking Imports


# === Public Exports === #

Source = harmos.Source

# === Constants === #

# === Types === #

# === Classes === #


class CaptureGapReason(IntEnum):
    TRUNCATED = CaptureGapReasonMessage.Value("CAPTURE_GAP_REASON_TRUNCATED")
    REPLACED = CaptureGapReasonMessage.Value("CAPTURE_GAP_REASON_REPLACED")
    VANISHED = CaptureGapReasonMessage.Value("CAPTURE_GAP_REASON_VANISHED")
    INTERRUPTED = CaptureGapReasonMessage.Value("CAPTURE_GAP_REASON_INTERRUPTED")


@dataclass(frozen=True)
class CapturedArtifact:
    artifact: str
    size_bytes: int


@dataclass(frozen=True)
class CaptureGap:
    path: str
    offset: int
    reason: CaptureGapReason


@dataclass(frozen=True)
class CaptureResult:
    artifacts: tuple[CapturedArtifact, ...]
    gaps: tuple[CaptureGap, ...]

    @classmethod
    def _from_wire(cls, reply: CapturesCopyResponse | CapturesStopResponse) -> Self:
        return cls(
            tuple(CapturedArtifact(item.artifact, item.size_bytes) for item in reply.artifacts),
            tuple(CaptureGap(item.path, item.offset, CaptureGapReason(item.reason)) for item in reply.gaps),
        )


class Capture:
    """A Running Stream or Mirror; Any Later Handler of the Execution Stops It, Otherwise the Execution's End Does."""

    def __init__(self, capture_id: int) -> None:
        self._capture_id = capture_id

    async def stop(self) -> CaptureResult:
        return CaptureResult._from_wire(await _logs.host().files.captures.stop(self._capture_id))


@dataclass(frozen=True)
class Environment:
    backend_pid: int
    in_step: bool


# === Public Functions === #

# === Private Functions === #

# === Entry Point === #
