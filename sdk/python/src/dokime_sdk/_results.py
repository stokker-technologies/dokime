# ***
#
# dokime-rust-workspace
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Results Read From the Host or a Saved Archive, Converted Once So Both Return the Same Values."""

# === Imports === #

# Standard Library Imports
from collections.abc import Callable, Collection, Iterable, Sequence
from datetime import UTC
from fractions import Fraction
from pathlib import Path
from typing import TYPE_CHECKING, cast

# Third Party Imports
from google.protobuf.descriptor import FieldDescriptor
from google.protobuf.descriptor_pb2 import DescriptorProto
from google.protobuf.message import DecodeError, Message

# Local Imports
from ._expressions import Expression, FieldExpression, reference
from ._generated.proto.host.v1.evidence.notes_pb2 import OperatorNote
from ._generated.proto.host.v1.evidence_pb2 import Statistics as StatisticsMessage
from ._generated.proto.host.v1.executions_pb2 import ExecutionCriterion, ExecutionOutcome, MaterializedParameter
from ._generated.proto.model.v1.evidence_pb2 import ArtifactMetadata
from ._generated.proto.model.v1.scalar_pb2 import Value
from ._rows import _Row
from ._values import (
    Artifact,
    ArtifactState,
    CheckResult,
    CriterionResult,
    CriterionStatus,
    Note,
    Outcome,
    ResultStatus,
    Scalar,
    Statistics,
    Termination,
    decode,
)

# Type Checking Imports
if TYPE_CHECKING:
    import polars

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #

# === Public Functions === #


def outcome(value: ExecutionOutcome) -> Outcome:
    """Raises ValueError for a Status or Termination This SDK Does Not Know."""
    attribution = value.WhichOneof("attribution")
    if attribution == "not_evaluated":
        missing = value.not_evaluated
        return Outcome(ResultStatus.PENDING, attribution, missing.reason, Termination(missing.termination))
    if attribution == "evaluated":
        return Outcome(ResultStatus(value.evaluated.status), attribution, value.evaluated.reason)
    if attribution == "declared":
        declared = value.declared
        return Outcome(ResultStatus(declared.status), attribution, declared.reason, importer=declared.importer)
    raise ValueError("The Execution Has No Outcome Yet")


def parameters(rows: Iterable[MaterializedParameter]) -> dict[str, Scalar]:
    return {row.name: decode(row.value) for row in rows}


def criteria(rows: Iterable[ExecutionCriterion]) -> tuple[CriterionResult, ...]:
    return tuple(
        CriterionResult(
            row.metadata.identifier,
            row.metadata.label,
            CriterionStatus(row.status),
            tuple(
                CheckResult(
                    judged.check.label,
                    decode(judged.check.value),
                    judged.passed,
                    min=_limit(judged.check, "min"),
                    max=_limit(judged.check, "max"),
                    equals=_limit(judged.check, "equals"),
                    unit=judged.check.unit,
                )
                for judged in row.checks
            ),
            row.message,
            row.evaluated_at.ToDatetime(tzinfo=UTC) if row.HasField("evaluated_at") else None,
        )
        for row in rows
    )


def artifact(value: ArtifactMetadata, path: Path | None = None) -> Artifact:
    return Artifact(
        value.artifact_id,
        value.filename,
        value.content_type,
        value.size_bytes,
        bytes.fromhex(value.sha256),
        ArtifactState(value.state),
        value.scope.cycle_id or None,
        value.scope.execution_id or None,
        value.caption,
        path,
    )


def note(value: OperatorNote) -> Note:
    return Note(
        value.note_id,
        value.message,
        value.author if value.HasField("author") else None,
        value.created_at.ToDatetime(tzinfo=UTC),
        value.scope.cycle_id,
        value.scope.execution_id or None,
    )


def statistics[N: (int, float)](value: StatisticsMessage) -> Statistics[N]:
    def own(item: Value) -> N:
        number = decode(item)
        # A Total Past 64 Bits Travels as an Exact Fraction Over One.
        return cast(N, int(number) if isinstance(number, Fraction) else number)

    def real(item: Value) -> float:
        return float(cast(Fraction | float, decode(item)))

    return Statistics(
        count=value.count,
        min=own(value.min),
        max=own(value.max),
        first=own(value.first),
        last=own(value.last),
        sum=own(value.sum),
        mean=real(value.mean),
        stddev=value.stddev,
        median=real(value.median),
        p05=real(value.p05),
        p95=real(value.p95),
        p99=real(value.p99),
    )


def stream_field(field: object) -> tuple[str, str]:
    """The Stream and Field a Statistics Call Names."""
    if not isinstance(field, FieldExpression) or cast(Expression, field).message.WhichOneof("kind") != "stream":
        raise TypeError("Read Statistics: Pass One Stream Field, Such as Rail.voltage; a Calculated Value Has None")
    selected = reference(field)
    return selected.identifier, selected.field


def saved_name(kind: str, names: Sequence[str], identifier: str) -> str:
    """The Name an Execution Saved a Class Under: the Plugin's Identifier, Then the Class's, as in `psu.rail`."""
    found = [identifier] if identifier in names else [name for name in names if name.endswith(f".{identifier}")]
    if len(found) == 1:
        return found[0]
    if found:
        raise ValueError(f"Read {kind} {identifier}: Several End in That Name, So Pass One as Text: {', '.join(found)}")
    raise ValueError(f"Read {kind} {identifier}: Select One This Execution Declared: {', '.join(names) or 'None'}")


def decoder(name: str, message: type[Message], row_type: type[_Row] | None) -> Callable[[bytes], object]:
    """Reads Saved Rows as Their Class, or as Dictionaries Without One; Raises ValueError When the Saved Fields Differ."""
    if row_type is not None:
        match_fields(name, message, row_type)

    def read(payload: bytes) -> object:
        try:
            return plain(message.FromString(payload)) if row_type is None else row_type._decode(row_type._message().FromString(payload))
        except DecodeError as error:
            raise ValueError(f"The Saved {name} Row Does Not Match Its Frozen Message") from error

    return read


def match_fields(name: str, message: type[Message], row_type: type[_Row]) -> None:
    # Fields Decide, Not the Message's Name: a Class May Read a Stream Another Plugin or Language Declared.
    if _message_definition(message) != _message_definition(row_type._message()):
        raise ValueError(f"The Frozen Fields of {name} Differ From {row_type.__name__}'s")


def selected_fields(stream: str, declared: Iterable[str], fields: Collection[str]) -> list[str]:
    """The Row Fields a Selection Reads, in Name Order; a Dotted Field Selects Its Top-Level One, as the Host Selects It."""
    names = set(declared)
    selected = {field.split(".")[0] for field in fields}
    if unknown := sorted(selected - names):
        raise ValueError(f"Read Samples: Select Fields {stream} Declares; It Has No {', '.join(unknown)}")
    return sorted(selected or names)


def frame_columns(stream: str, message: type[Message], fields: Collection[str]) -> "dict[str, polars.DataType | type[polars.DataType]]":
    """The Selected Fields With the Column Types the Stream's Saved File Has; a Map Stays a Dictionary."""
    import polars

    kinds = {
        FieldDescriptor.CPPTYPE_INT32: polars.Int32,
        FieldDescriptor.CPPTYPE_INT64: polars.Int64,
        FieldDescriptor.CPPTYPE_UINT32: polars.UInt32,
        FieldDescriptor.CPPTYPE_UINT64: polars.UInt64,
        FieldDescriptor.CPPTYPE_DOUBLE: polars.Float64,
        FieldDescriptor.CPPTYPE_FLOAT: polars.Float32,
        FieldDescriptor.CPPTYPE_BOOL: polars.Boolean,
        FieldDescriptor.CPPTYPE_ENUM: polars.Int32,
    }

    def column(field: FieldDescriptor) -> "polars.DataType | type[polars.DataType]":
        kind = kinds.get(field.cpp_type, polars.Binary if field.type == FieldDescriptor.TYPE_BYTES else polars.String)
        if field.message_type is not None:
            if field.message_type.GetOptions().map_entry:
                return polars.Object
            kind = polars.Struct({child.name: column(child) for child in field.message_type.fields})
        return polars.List(kind) if field.is_repeated else kind

    declared = message.DESCRIPTOR.fields_by_name
    return {name: column(cast(FieldDescriptor, declared[name])) for name in selected_fields(stream, declared, fields)}


def plain(message: Message) -> dict[str, object]:
    """A Message as a Dictionary: Every Field Is Present, an Unset One Is None and an Enum Is Its Number."""

    def convert(kind: object | None, value: object) -> object:
        return value if kind is None else plain(cast(Message, value))

    values: dict[str, object] = {}
    for field in message.DESCRIPTOR.fields:
        value = getattr(message, field.name)
        if field.message_type is not None and field.message_type.GetOptions().map_entry:
            kind = field.message_type.fields_by_name["value"].message_type
            values[field.name] = {key: convert(kind, value[key]) for key in value}
        elif field.is_repeated:
            values[field.name] = [convert(field.message_type, item) for item in value]
        else:
            values[field.name] = None if field.has_presence and not message.HasField(field.name) else convert(field.message_type, value)
    return values


# === Private Functions === #


def _limit(check: Message, name: str) -> Scalar:
    return decode(getattr(check, name)) if check.HasField(name) else None


def _message_definition(message_type: type[Message]) -> DescriptorProto:
    descriptor = message_type.DESCRIPTOR
    definition = DescriptorProto()
    descriptor.CopyToProto(definition)
    definition.ClearField("name")
    pending = [(definition, descriptor)]
    while pending:
        message, source = pending.pop()
        for field in message.field:
            field.json_name = source.fields_by_name[field.name].json_name
        pending.extend((nested, source.nested_types_by_name[nested.name]) for nested in message.nested_type)
    return definition


# === Entry Point === #
