# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Lossless Scalar Conversion at the Protobuf Boundary."""

# === Imports === #

# Standard Library Imports
from collections.abc import Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from enum import IntEnum
from fractions import Fraction
from pathlib import Path
from typing import ClassVar, TypeVar

# Third Party Imports
from google.protobuf.duration_pb2 import Duration
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import FileReference

# Local Imports
from ._generated.proto.model.v1.scalar_pb2 import ExactNumber, FileValue, Null, Value, ValueList

# Type Checking Imports

# === Public Exports === #


# === Constants === #

# === Types === #

type Scalar = File | None | bool | int | float | str | bytes | Fraction | datetime | list[Scalar] | tuple[Scalar, ...]

# === Classes === #


@dataclass(frozen=True)
class File:
    """An Immutable File Parameter, Available Locally During Execution."""

    name: str
    digest: str
    _wire: bytes
    _path: Path | None = None
    _asset: str = ""

    @classmethod
    def asset(cls, path: str) -> "File":
        """A File Shipped With the Plugin, as the Default of a File Parameter: `File.asset("assets/project.xml")`."""
        return cls(path.rsplit("/", 1)[-1], "", b"", _asset=path)

    @classmethod
    def uploaded(cls, name: str, file: FileReference) -> "File":
        """Select a Published Root Upload for Materialization."""
        return cls(name, file.sha256.hex(), FileValue(name=name, file=file).SerializeToString())

    @property
    def path(self) -> Path:
        if self._path is None:
            raise ValueError("Read Input: Open File.path in an Execution Handler After Materialization")
        return self._path

    def __str__(self) -> str:
        return self.name


class ResultStatus(IntEnum):
    UNSPECIFIED = 0
    PENDING = 1
    PASSED = 2
    FAILED = 3
    BLOCKED = 4


class CriterionStatus(IntEnum):
    UNSPECIFIED = 0
    PENDING = 1
    PASSED = 2
    FAILED = 3
    ERRORED = 4
    """The evaluation raised an error, so it neither passed nor failed."""
    NOT_EVALUATED = 5
    """The execution was sealed before the criterion was evaluated."""


class ArtifactState(IntEnum):
    UNSPECIFIED = 0
    COMPLETE = 1
    GROWING = 2


class Termination(IntEnum):
    UNSPECIFIED = 0
    COMPLETED = 1
    FAILED = 2
    INTERRUPTED = 4
    NOT_RUN = 5
    STOPPED = 6


@dataclass(frozen=True)
class Outcome:
    status: ResultStatus
    attribution: str
    reason: str
    termination: Termination | None = None
    importer: str | None = None


@dataclass(frozen=True)
class CheckResult:
    """One Value a Criterion Judged, With the Limits It Was Held To."""

    label: str
    value: "Scalar"
    passed: bool
    min: "Scalar" = None
    max: "Scalar" = None
    equals: "Scalar" = None
    unit: str = ""


@dataclass(frozen=True)
class CriterionResult:
    """A Criterion's Result; `checks` Is Empty When It Answered Pass or Fail Alone, and `message` Says Why It Has No Result."""

    identifier: str
    label: str
    status: CriterionStatus
    checks: tuple[CheckResult, ...] = ()
    message: str = ""
    evaluated_at: datetime | None = None


@dataclass(frozen=True)
class Progress:
    phase: str
    completed: int
    total: int
    label: str
    sealed: bool


@dataclass(frozen=True)
class Note:
    identifier: str
    text: str
    author: str | None
    created_at: datetime
    cycle: str
    execution: str | None


@dataclass(frozen=True)
class Artifact:
    """An Attached File; `path` Is Where an Opened Archive Holds It, and None on a Live Execution."""

    identifier: str
    name: str
    mime: str
    size_bytes: int
    sha256: bytes
    state: ArtifactState
    cycle: str | None
    execution: str | None
    caption: str = ""
    path: Path | None = None


@dataclass(frozen=True)
class CatalogTemplate:
    identifier: str
    label: str
    suite: str
    available: bool


@dataclass(frozen=True)
class PromptField:
    """One Field of a Form: `value` Is What It Opened With, None While It Is Blank."""

    name: str
    label: str
    unit: str
    value: "Scalar"
    choices: "tuple[Scalar, ...]"
    required: bool


@dataclass(frozen=True)
class PromptQuestion:
    """A Question With `choices`, or a Form With `fields`."""

    identifier: str
    label: str
    text: str
    choices: tuple[str, ...]
    fields: tuple[PromptField, ...]
    execution: str


@dataclass(frozen=True)
class PromptAnswer:
    """The `choice` Taken, the `values` of a Form by Field Name, or `cancelled`. A Field Left Out Keeps Its Value."""

    choice: str = ""
    values: Mapping[str, "Scalar"] = field(default_factory=dict)
    cancelled: bool = False


@dataclass(frozen=True)
class Statistics[T]:
    """One Field's Values Summarized; T Is the Field's Own Type, So a Whole Number Stays Exact at Any Size.

    `median` and the percentiles are exact for a saved result, a sealed run or a named step; over a whole run that is
    still open they are estimates within one histogram bin. The other figures are always exact.
    """

    __type_params__: ClassVar[tuple[TypeVar, ...]]

    count: int
    min: T
    max: T
    first: T
    last: T
    sum: T
    mean: float
    stddev: float
    median: float
    p05: float
    p95: float
    p99: float


@dataclass(frozen=True)
class RecordRow[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    identifier: str
    sequence: int
    timestamp_ns: int
    received_at_ns: int
    record_type: str
    schema_version: int
    source: str
    value: T


@dataclass(frozen=True)
class SampleRow[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    identifier: str
    sequence: int
    timestamp_ns: int
    received_at_ns: int
    stream: str
    schema_version: int
    source: str
    value: T
    values: Mapping[str, Scalar]


# === Public Functions === #


def seconds(value: float | timedelta) -> float:
    """A Duration in Seconds, Stated as a Number of Them or a timedelta."""
    return value.total_seconds() if isinstance(value, timedelta) else float(value)


def duration(value: float | timedelta) -> Duration:
    nanoseconds = round(seconds(value) * 1_000_000_000)
    return Duration(seconds=nanoseconds // 1_000_000_000, nanos=nanoseconds % 1_000_000_000)


def encode(value: Scalar) -> Value:
    if isinstance(value, File):
        if value._asset:
            raise ValueError(f"Encode File {value.name}: Declare an Asset as a Parameter's Default; Pass File.uploaded for Another File")
        return Value(file=FileValue.FromString(value._wire))
    if value is None:
        return Value(null=Null())
    if isinstance(value, bool):
        return Value(boolean=value)
    if isinstance(value, Fraction):
        return Value(exact=ExactNumber(negative=value < 0, numerator=str(abs(value.numerator)), denominator=str(value.denominator)))
    if isinstance(value, int):
        if value < -(2**63) or value >= 2**64:
            return encode(Fraction(value))
        return Value(unsigned_integer=value) if value >= 2**63 else Value(integer=value)
    if isinstance(value, float):
        return Value(number=value)
    if isinstance(value, str):
        return Value(text=value)
    if isinstance(value, bytes):
        return Value(data=value)
    if isinstance(value, (list, tuple)):
        return Value(list=ValueList(values=[encode(item) for item in value]))
    if isinstance(value, datetime):
        if value.tzinfo is None:
            raise ValueError("Datetime values require a timezone")
        timestamp = Timestamp()
        timestamp.FromDatetime(value)
        return Value(datetime=timestamp)
    raise TypeError(f"Unsupported Dokime value: {type(value).__name__}")


def decode(value: Value) -> Scalar:
    kind = value.WhichOneof("kind")
    if kind is None:
        raise ValueError("Dokime Value has no kind")
    if kind == "file":
        return File(value.file.name, value.file.sha256.hex(), value.file.SerializeToString())
    if kind == "null":
        return None
    if kind == "list":
        return [decode(item) for item in value.list.values]
    if kind == "exact":
        return Fraction((-1 if value.exact.negative else 1) * int(value.exact.numerator), int(value.exact.denominator))
    if kind == "datetime":
        return value.datetime.ToDatetime(tzinfo=UTC)
    if kind == "boolean":
        return value.boolean
    if kind == "integer":
        return value.integer
    if kind == "unsigned_integer":
        return value.unsigned_integer
    if kind == "number":
        return value.number
    if kind == "text":
        return value.text
    if kind == "data":
        return value.data
    raise ValueError(f"Decode Value: Unsupported Kind {kind}")


# === Private Functions === #

# === Entry Point === #
