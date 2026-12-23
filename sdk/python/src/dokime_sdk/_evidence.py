# ***
#
# Dokime
#
# SPDX-License-Identifier: Apache-2.0
#
# ***

"""Evidence Queries Read at a Frozen Cut or Followed Live"""

# === Imports === #

# Standard Library Imports
from collections.abc import AsyncGenerator, AsyncIterator, Awaitable, Callable, Sequence
from datetime import datetime
from functools import partial
from types import MappingProxyType
from typing import TYPE_CHECKING, ClassVar, Protocol, TypeVar, cast

# Third Party Imports
from google.protobuf.descriptor_pb2 import DescriptorProto
from google.protobuf.message import DecodeError, Message
from google.protobuf.timestamp_pb2 import Timestamp
from harmos import PageRequest, ReadCut

# Local Imports
from ._authoring import frozen_step
from ._expressions import Expression, reference
from ._generated.proto.host.v1.evidence.records_pb2 import (
    CapturedRecord,
    CapturedRecordSelection,
    RecordsListResponse,
)
from ._generated.proto.host.v1.evidence.samples_pb2 import SamplesListResponse, TelemetrySample
from ._generated.proto.host.v1.executions_pb2 import EXECUTION_STATE_OPEN
from ._generated.proto.model.v1.evidence_pb2 import EvidenceScope, Window
from ._rows import Record, Stream, _Row
from ._transport import call, empty, invalid, reopen
from ._values import RecordRow, SampleRow, Scalar, decode

# Type Checking Imports
if TYPE_CHECKING:
    import polars

    from ._client import Execution
    from .templates._context import Context

# === Public Exports === #

# === Constants === #

# === Types === #

# === Classes === #


class RecordsReader(Protocol):
    async def list(
        self,
        record_type: str,
        versions: list[int],
        between: Window,
        selection: CapturedRecordSelection,
        latest: bool,
        *,
        at: ReadCut | None = None,
        page: PageRequest | None = None,
    ) -> RecordsListResponse: ...


class RecordsQuery[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(
        self,
        name: str,
        execution: str,
        reader: RecordsReader,
        decoder: Callable[[bytes], Awaitable[T]],
        *,
        step: str = "",
        live: "Execution | None" = None,
    ) -> None:
        self._name = name
        self._execution = execution
        self._reader = reader
        self._decoder = decoder
        self._step = step
        # A Client Execution Binds Frozen Schemas and Follows Live Rows; a Plugin's Context Query Reads Frozen Cuts Only.
        self._live = live
        self._at: ReadCut | None = None

    @classmethod
    def _for_execution(
        cls,
        execution: "Execution",
        declaration: type[Record] | str,
        *,
        step: str | None = None,
        row_type: type[Record] | None = None,
    ) -> "RecordsQuery[T]":
        name, row = _selector(execution, declaration, row_type)

        async def decode(payload: bytes) -> T:
            return cast(T, await _decode(execution, name, payload, row))

        detail = execution._detail
        selected = "" if step is None else frozen_step(detail.origin.plugin_run.test_case, detail.admitted_template.identifier, step)
        return cls(name, execution.identifier, execution._client._transport.evidence.records, decode, step=selected, live=execution)

    @classmethod
    def _for_context(cls, context: "Context", declaration: type[Record], *, step: str = "") -> "RecordsQuery[T]":
        name = context._resolve(declaration)

        async def decode(payload: bytes) -> T:
            return cast(T, _row(declaration, payload))

        return cls(name, context.execution, context._host.evidence.records, decode, step=step)

    def _selection(self) -> CapturedRecordSelection:
        return CapturedRecordSelection(scope=EvidenceScope(execution_id=self._execution, step_id=self._step or None))

    async def _page(self, cursor: PageRequest) -> RecordsListResponse:
        if self._live is not None:
            await _prepare(self._live, self._name)
        reply = await call(
            "evidence.records.list",
            self._reader.list(
                self._name,
                [],
                Window(),
                self._selection(),
                False,
                at=self._at,
                page=cursor,
            ),
        )
        if self._at is None:
            self._at = reply.resolved_at
        elif self._at != reply.resolved_at:
            raise invalid("evidence.records.list", "The Evidence Read Cut Changed")
        return reply

    async def _decode(self, row: CapturedRecord, operation: str = "evidence.records.list") -> RecordRow[T]:
        if row.record_type != self._name or row.scope.execution_id != self._execution:
            raise invalid(operation, "The Host Returned a Record Outside the Selected Execution or Type")
        value = await self._decoder(row.payload)
        return RecordRow(
            row.record_id,
            row.sequence,
            _nanoseconds(row.timestamp),
            _nanoseconds(row.received_at),
            row.record_type,
            row.schema_version,
            row.source,
            value,
        )

    async def pages(self, *, page_size: int = 0) -> AsyncIterator[list[RecordRow[T]]]:
        _page_size(page_size)
        cursor = PageRequest(page_size=page_size)
        tokens: set[str] = set()
        while True:
            reply = await self._page(cursor)
            yield [await self._decode(row) for row in reply.records]
            if not reply.next_page_token:
                return
            _advance(cursor, reply.next_page_token, tokens)

    async def read(self, *, limit: int = 0) -> list[RecordRow[T]]:
        _page_size(limit)
        if limit == 0:
            reply = await self._page(PageRequest())
            return [await self._decode(row) for row in reply.records]
        rows: list[RecordRow[T]] = []
        async for page in self.pages(page_size=limit):
            rows.extend(page[: limit - len(rows)])
            if len(rows) == limit:
                break
        return rows

    async def count(self) -> int:
        return (await self._page(PageRequest(page_size=1))).count

    async def last(self) -> T:
        reply = await self._page(PageRequest(page_size=1))
        if not reply.HasField("last"):
            raise empty("evidence.records.list", "The Selected Records Are Empty")
        return (await self._decode(reply.last)).value

    async def follow(self) -> AsyncGenerator[RecordRow[T]]:
        """Yield the Captured Rows, Then Each New Row as It Is Captured, Until the Execution Closes."""
        execution = self._live
        if execution is None:
            raise ValueError("Follow Records: Select Them Through a Client Execution")
        await _prepare(execution, self._name)
        records = execution._client._transport.evidence.records
        frames = reopen(
            "evidence.records.watch",
            lambda: records.watch(self._name, [], Window(), self._selection()),
            execution._client._reconnect_timeout,
            closed=partial(_closed, execution),
        )
        after = -1
        try:
            async for frame in frames:
                for row in frame.records:
                    if row.sequence > after:
                        after = row.sequence
                        yield await self._decode(row, "evidence.records.watch")
        finally:
            await frames.aclose()


class SamplesSelection:
    """The Samples a Running Execution Has Saved of One Stream, Over the Whole Run or One Step."""

    def __init__(self, context: "Context", stream: type[Stream], step: str) -> None:
        self._context = context
        self._stream = context._resolve(stream)
        self._step = step

    async def count(self) -> int:
        return await self._context._host.evidence.samples.count(self._context.execution, self._stream, self._step)


class SamplesQuery[T]:
    __type_params__: ClassVar[tuple[TypeVar, ...]]

    def __init__(
        self,
        execution: "Execution",
        stream: type[Stream] | str,
        *,
        fields: Sequence[Expression | str] = (),
        between: tuple[datetime | None, datetime | None] | None = None,
        row_type: type[Stream] | None = None,
    ) -> None:
        self._execution = execution
        self._name, self._row_type = _selector(execution, stream, row_type)
        self._fields = tuple(item if isinstance(item, str) else reference(item).field for item in fields)
        self._between = Window()
        for field, value in zip(("start", "end"), between or (None, None), strict=True):
            if value is None:
                continue
            if value.tzinfo is None:
                raise ValueError("Read Samples: Supply Timezone-Aware Bounds")
            getattr(self._between, field).FromDatetime(value)
        self._at: ReadCut | None = None
        self._kinds: dict[str, set[str]] = {}

    async def _page(self, cursor: PageRequest, *, latest: bool = False) -> SamplesListResponse:
        reply = await call(
            "evidence.samples.list",
            self._execution._client._transport.evidence.samples.list(
                EvidenceScope(execution_id=self._execution.identifier),
                [self._name],
                [],
                self._fields,
                [],
                [],
                self._between,
                latest,
                at=self._at,
                page=cursor,
            ),
        )
        if self._at is None:
            self._at = reply.resolved_at
        elif self._at != reply.resolved_at:
            raise invalid("evidence.samples.list", "The Evidence Read Cut Changed")
        return reply

    async def _decode(self, raw: TelemetrySample, operation: str = "evidence.samples.list") -> SampleRow[T]:
        if raw.stream != self._name or raw.scope.execution_id != self._execution.identifier:
            raise invalid(operation, "The Host Returned a Sample Outside the Selected Execution or Stream")
        values: dict[str, Scalar] = {}
        for name, value in raw.values.values.items():
            self._kinds.setdefault(name, set()).add(value.WhichOneof("kind") or "null")
            values[name] = decode(value)
        return SampleRow(
            raw.sample_id,
            raw.sequence,
            _nanoseconds(raw.timestamp),
            _nanoseconds(raw.received_at),
            raw.stream,
            raw.schema_version,
            raw.source,
            cast(T, await _decode(self._execution, self._name, raw.payload, self._row_type)),
            MappingProxyType(values),
        )

    async def pages(self, *, page_size: int = 0) -> AsyncIterator[list[SampleRow[T]]]:
        _page_size(page_size)
        await _prepare(self._execution, self._name)
        cursor = PageRequest(page_size=page_size)
        tokens: set[str] = set()
        while True:
            reply = await self._page(cursor)
            yield [await self._decode(sample) for sample in reply.samples]
            if not reply.next_page_token:
                return
            _advance(cursor, reply.next_page_token, tokens)

    async def last(self) -> T:
        """The Newest Selected Sample's Row at the Query's Read Cut; a New Query Reads the Newest Durable Sample."""
        await _prepare(self._execution, self._name)
        reply = await self._page(PageRequest(page_size=1), latest=True)
        if not reply.samples:
            raise empty("evidence.samples.list", "The Selected Samples Are Empty")
        return (await self._decode(reply.samples[-1])).value

    def follow(self) -> AsyncGenerator[SampleRow[T]]:
        """Yield the Captured Samples, Then Each New Sample as It Is Captured, Until the Execution Closes."""
        return self._follow(latest=False)

    async def _follow(self, *, latest: bool) -> AsyncGenerator[SampleRow[T]]:
        # With latest, Every Pass Reads Only the Newest Sample Beyond the Previous One.
        await _prepare(self._execution, self._name)
        samples = self._execution._client._transport.evidence.samples
        frames = reopen(
            "evidence.samples.watch",
            lambda: samples.watch(
                EvidenceScope(execution_id=self._execution.identifier),
                [self._name],
                [],
                self._fields,
                [],
                [],
                self._between,
                latest,
                page=PageRequest(page_size=1) if latest else None,
            ),
            self._execution._client._reconnect_timeout,
            closed=partial(_closed, self._execution),
        )
        after = -1
        try:
            async for frame in frames:
                for sample in frame.samples:
                    if sample.sequence > after:
                        after = sample.sequence
                        yield await self._decode(sample, "evidence.samples.watch")
        finally:
            await frames.aclose()

    async def collect(self, *, max_rows: int = 100_000) -> list[SampleRow[T]]:
        if max_rows <= 0:
            raise ValueError("Read Samples: Supply a Positive Row Bound")
        rows: list[SampleRow[T]] = []
        async for page in self.pages():
            rows.extend(page)
            if len(rows) > max_rows:
                raise ValueError("Read Samples: Narrow the Selection or Increase max_rows")
        return rows

    async def to_polars(self, *, max_rows: int = 100_000) -> "polars.DataFrame":
        import polars

        rows = await self.collect(max_rows=max_rows)
        columns = {
            "sequence": polars.Series("sequence", [row.sequence for row in rows], dtype=polars.UInt64),
            "timestamp": polars.Series("timestamp", [row.timestamp_ns for row in rows], dtype=polars.Int64).cast(
                polars.Datetime("ns", "UTC")
            ),
        }
        for name in sorted(self._kinds):
            kind = self._kinds[name] - {"null"}
            dtype = (
                {
                    "unsigned_integer": polars.UInt64,
                    "integer": polars.Int64,
                    "number": polars.Float64,
                    "boolean": polars.Boolean,
                    "text": polars.String,
                    "data": polars.Binary,
                }.get(next(iter(kind)), polars.Object)
                if len(kind) == 1
                # A Field Every Sample Left Out Has No Type, but Still Calculates.
                else (polars.Object if kind else polars.Null)
            )
            columns[name] = polars.Series(name, [row.values.get(name) for row in rows], dtype=dtype)
        return polars.DataFrame(list(columns.values()))


# === Public Functions === #

# === Private Functions === #


def _selector[R: Record | Stream](
    execution: "Execution", declaration: type[R] | str, row_type: type[R] | None
) -> tuple[str, type[R] | None]:
    if isinstance(declaration, str):
        if not declaration:
            raise ValueError("Read Evidence: Supply a Nonempty Selector")
        return declaration, row_type
    if row_type is not None:
        raise TypeError("Read Evidence: Pass row_type Only With an Identifier; a Class Already Names Its Rows")
    if "." in declaration.identifier:
        return declaration.identifier, declaration
    template = execution._client.plugins._templates.get(execution.case.template)
    if template is None:
        raise ValueError(f"Read {declaration.__name__}: Register Its Plugin, or State the Qualified Identifier on the Class")
    return template.resolve(declaration), declaration


async def _closed(execution: "Execution") -> bool:
    # Every Pass Replays Its Selection; a Clean End Is Final Only for a Pass Opened After the Execution Closed.
    await execution.refresh()
    return execution._detail.summary.state != EXECUTION_STATE_OPEN


async def _prepare(execution: "Execution", name: str) -> None:
    if not execution._detail.HasField("schemas"):
        await execution.refresh()
    await execution._client._schemas.get(execution._client._transport, execution._detail)
    if name not in {*execution.record_types, *execution.streams}:
        raise invalid("evidence.decode", "The Selector Has No Frozen Message Binding")


async def _decode[R: Record | Stream](execution: "Execution", name: str, payload: bytes, row_type: type[R] | None) -> R | Message:
    try:
        if not execution._detail.HasField("schemas"):
            await execution.refresh()
        value = await execution._client._schemas.decode(execution._client._transport, execution._detail, name, payload)
    except (DecodeError, ValueError) as error:
        raise invalid("evidence.decode", str(error)) from error
    if row_type is None:
        return value
    # Fields Decide, Not the Message's Name: a Class May Read a Stream Another Plugin or Language Declared.
    if _message_definition(type(value)) != _message_definition(row_type._message()):
        raise invalid("evidence.decode", f"The Frozen Fields of {name} Differ From {row_type.__name__}'s")
    return _row(row_type, payload)


def _row[R: _Row](row_type: type[R], payload: bytes) -> R:
    try:
        return row_type._decode(row_type._message().FromString(payload))
    except (DecodeError, ValueError) as error:
        raise invalid("evidence.decode", str(error)) from error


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


def _nanoseconds(timestamp: Timestamp) -> int:
    return timestamp.seconds * 1_000_000_000 + timestamp.nanos


def _page_size(value: int) -> None:
    if value < 0:
        raise ValueError("Read Evidence: Supply a Nonnegative Page Size or Limit")


def _advance(cursor: PageRequest, token: str, tokens: set[str]) -> None:
    if token in tokens:
        raise invalid("evidence.list", "The Host Repeated a Page Token")
    tokens.add(token)
    cursor.page_token = token


# === Entry Point === #
